//! The face models, run through ONNX Runtime: YuNet finds faces and their
//! landmarks, SFace turns each into a signature ([`super::matching`]). They
//! run on the graphics card where ONNX Runtime can use one (DirectML on
//! Windows, Core ML on Apple silicon), else on the processor.
//!
//! ONNX Runtime is a library Pley loads when it first scans
//! ([`super::models`] downloads it), not one it is built with: servers that
//! never scan don't carry it.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow};
use image::RgbImage;
use image::imageops::{self, FilterType};
use ort::environment::Environment;
use ort::ep::ExecutionProviderDispatch;
use ort::session::Session;
use ort::session::builder::{GraphOptimizationLevel, SessionBuilder};
use ort::value::Tensor;

use super::matching::{DIM, Signature};
use super::vision::{self, ALIGNED_SIZE, Found, StrideOut};

/// Faces the detector is less sure of than this are left out.
pub const DETECT_AT: f32 = 0.6;
/// A cast photo is looked at in a square this many pixels across, then the
/// next: a face filling a large photo can be too big for the detector, a
/// small one too small. Multiples of 32, as the detector takes them.
const PHOTO_SIDES: [u32; 3] = [320, 640, 160];
/// Detector sessions kept, one per picture size: a film's frames and the
/// three photo squares.
const DETECTORS_KEPT: usize = 4;

/// ONNX Runtime allows one environment per process, even once the first is
/// let go: made for the first engine and kept for the next.
static ENVIRONMENT: OnceLock<Environment> = OnceLock::new();

pub struct Engine {
    environment: Environment,
    device: &'static str,
    provider: Option<ExecutionProviderDispatch>,
    detector_model: PathBuf,
    /// The detector made for each input size it has seen (height, width),
    /// latest last: a graphics card runs it several times faster with its
    /// size fixed.
    detectors: Vec<((usize, usize), Session)>,
    recognizer: Session,
}

impl Engine {
    /// Loads ONNX Runtime from `runtime` and the models from their files, on
    /// the graphics card unless `processor_only`, falling back to the
    /// processor.
    pub fn load(runtime: &Path, detector: &Path, recognizer: &Path, processor_only: bool) -> Result<Engine> {
        let environment = environment(runtime)?;
        let mut tried = Vec::new();
        for (device, provider) in providers(processor_only) {
            let loaded = session(&environment, recognizer, provider.clone(), None).and_then(|recognizer| {
                // Made now so a provider that can't run the detector is
                // passed over here, not halfway through a scan.
                let first = session(&environment, detector, provider.clone(), Some(FIRST_SIZE))?;
                Ok((recognizer, first))
            });
            match loaded {
                Ok((recognizer, first)) => {
                    if !tried.is_empty() {
                        tracing::info!("face models on the {device}: {}", tried.join("; "));
                    }
                    return Ok(Engine {
                        environment,
                        device,
                        provider,
                        detector_model: detector.to_path_buf(),
                        detectors: vec![(FIRST_SIZE, first)],
                        recognizer,
                    });
                }
                Err(err) => tried.push(format!("{device} unavailable ({err:#})")),
            }
        }
        Err(anyhow!("the face models can't be loaded: {}", tried.join("; ")))
    }

    /// Where the models run: "DirectML", "Core ML" or "CPU".
    pub fn device(&self) -> &'static str {
        self.device
    }

    /// The faces in a picture, surest first.
    pub fn detect(&mut self, img: &RgbImage) -> Result<Vec<Found>> {
        let (data, h, w) = vision::yunet_input(img);
        let detector = self.detector((h, w))?;
        let input = Tensor::from_array(([1usize, 3, h, w], data)).map_err(|e| anyhow!("{e}"))?;
        let outputs = detector.run(ort::inputs![input]).map_err(|e| anyhow!("face detection: {e}"))?;
        let output = |name: String| -> Result<&[f32]> {
            let value = outputs.get(name.as_str()).with_context(|| format!("no {name} from the face detector"))?;
            Ok(value.try_extract_tensor::<f32>().map_err(|e| anyhow!("{name}: {e}"))?.1)
        };
        let stride = |s: usize| -> Result<StrideOut<'_>> {
            Ok(StrideOut {
                cls: output(format!("cls_{s}"))?,
                obj: output(format!("obj_{s}"))?,
                bbox: output(format!("bbox_{s}"))?,
                kps: output(format!("kps_{s}"))?,
            })
        };
        Ok(vision::yunet_faces(&[stride(8)?, stride(16)?, stride(32)?], w, DETECT_AT))
    }

    /// The signature of a face found in `img`, of length 1.
    pub fn signature(&mut self, img: &RgbImage, face: &Found) -> Result<Signature> {
        let data = vision::sface_input(img, &face.landmarks);
        let input = Tensor::from_array(([1usize, 3, ALIGNED_SIZE, ALIGNED_SIZE], data)).map_err(|e| anyhow!("{e}"))?;
        let outputs = self.recognizer.run(ort::inputs![input]).map_err(|e| anyhow!("face recognition: {e}"))?;
        let (_, values) = outputs[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("face recognition: {e}"))?;
        anyhow::ensure!(values.len() == DIM, "the face recognizer gave {} numbers, not {DIM}", values.len());
        let norm = values.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        Ok(std::array::from_fn(|i| values[i] / norm))
    }

    /// The signature of the biggest face in a cast member's photo, if it
    /// has one.
    pub fn headshot(&mut self, photo: &RgbImage) -> Result<Option<Signature>> {
        for side in PHOTO_SIDES {
            let scale = side as f32 / photo.width().max(photo.height()).max(1) as f32;
            let w = ((photo.width() as f32 * scale).round() as u32).clamp(1, side);
            let h = ((photo.height() as f32 * scale).round() as u32).clamp(1, side);
            // In the corner of a square, so every photo is one of three sizes.
            let mut square = RgbImage::new(side, side);
            imageops::replace(&mut square, &imageops::resize(photo, w, h, FilterType::Triangle), 0, 0);
            let faces = self.detect(&square)?;
            if let Some(face) = faces.iter().max_by(|a, b| a.area().total_cmp(&b.area())) {
                return Ok(Some(self.signature(&square, face)?));
            }
        }
        Ok(None)
    }

    /// The detector for an input this size (height, width), made the first
    /// time.
    fn detector(&mut self, size: (usize, usize)) -> Result<&mut Session> {
        if let Some(i) = self.detectors.iter().position(|(s, _)| *s == size) {
            let kept = self.detectors.remove(i);
            self.detectors.push(kept);
        } else {
            let made = session(&self.environment, &self.detector_model, self.provider.clone(), Some(size))?;
            if self.detectors.len() >= DETECTORS_KEPT {
                self.detectors.remove(0);
            }
            self.detectors.push((size, made));
        }
        Ok(&mut self.detectors.last_mut().expect("a detector was just kept").1)
    }
}

/// The process's ONNX Runtime environment, loaded from `runtime` the first
/// time.
fn environment(runtime: &Path) -> Result<Environment> {
    if let Some(environment) = ENVIRONMENT.get() {
        return Ok(environment.clone());
    }
    let environment = ort::init_from(runtime)
        .map_err(|e| anyhow!("ONNX Runtime: {e}"))?
        .with_name("pley-faces")
        // Microsoft's Windows builds report usage to Microsoft unless told not to.
        .with_telemetry(false)
        .build()
        .map_err(|e| anyhow!("ONNX Runtime: {e}"))?;
    Ok(ENVIRONMENT.get_or_init(|| environment).clone())
}

/// The frame size most films are scanned at (960 wide, 16:9, padded): the
/// detector made while loading.
const FIRST_SIZE: (usize, usize) = (544, 960);

/// Execution providers to try, in order, with the name people see.
fn providers(processor_only: bool) -> Vec<(&'static str, Option<ExecutionProviderDispatch>)> {
    let mut out = Vec::new();
    if !processor_only {
        #[cfg(windows)]
        out.push((
            "DirectML",
            Some(
                ort::ep::DirectML::default()
                    .with_device_filter(ort::ep::directml::DeviceFilter::Gpu)
                    .with_performance_preference(ort::ep::directml::PerformancePreference::HighPerformance)
                    .build()
                    .error_on_failure(),
            ),
        ));
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        out.push(("Core ML", Some(ort::ep::CoreML::default().build().error_on_failure())));
    }
    out.push(("CPU", None));
    out
}

/// A session for `model` on `provider` (the processor when none), with the
/// detector's input fixed at `size` (height, width) when given.
fn session(
    environment: &Environment,
    model: &Path,
    provider: Option<ExecutionProviderDispatch>,
    size: Option<(usize, usize)>,
) -> Result<Session> {
    let err = |e: ort::Error<SessionBuilder>| anyhow!("{e}");
    let mut builder = Session::builder(environment)
        .map_err(|e| anyhow!("{e}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(err)?;
    if let Some((h, w)) = size {
        builder = builder
            .with_dimension_override("batch", 1)
            .map_err(err)?
            .with_dimension_override("height", h as i64)
            .map_err(err)?
            .with_dimension_override("width", w as i64)
            .map_err(err)?;
    }
    if let Some(provider) = provider {
        // DirectML runs one operation at a time, without memory patterns.
        builder = builder.with_memory_pattern(false).map_err(err)?.with_parallel_execution(false).map_err(err)?;
        builder = builder.with_execution_providers([provider]).map_err(err)?;
    }
    builder.commit_from_file(model).map_err(|e| anyhow!("{}: {e}", model.display()))
}
