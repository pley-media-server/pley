//! The system's media controls: what plays, in the Xbox guide and on a phone's remote, and their
//! buttons as the app's keys.

use std::sync::{Mutex, PoisonError};

use pley_base::Key;
use pley_core::device::NowPlaying;
use windows::Foundation::TypedEventHandler;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton as Button,
    SystemMediaTransportControlsButtonPressedEventArgs,
};
use windows::core::Result;

use crate::window::Keys;

pub struct Controls {
    system: SystemMediaTransportControls,
    shown: Mutex<Option<NowPlaying>>,
}

impl Controls {
    /// The controls of the calling thread's window, whose buttons are pressed on `keys`.
    pub fn new(keys: Keys) -> Result<Controls> {
        let system = SystemMediaTransportControls::GetForCurrentView()?;
        system.SetIsEnabled(false)?;
        let pressed = move |args: &SystemMediaTransportControlsButtonPressedEventArgs| {
            if let Some(key) = key_of(args.Button()?) {
                keys.press(key);
            }
            Ok(())
        };
        system.ButtonPressed(&TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| pressed(args.ok()?)))?;
        Ok(Controls { system, shown: Mutex::new(None) })
    }

    /// Shows what plays, or nothing.
    pub fn show(&self, what: Option<&NowPlaying>) {
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        if shown.as_ref() == what {
            return;
        }
        let told = match what {
            Some(now) => self.tell(now, shown.as_ref()),
            None => self.clear(),
        };
        if let Err(e) = told {
            log::warn!("the system's media controls say what was: {e}");
        }
        *shown = what.cloned();
    }

    fn tell(&self, now: &NowPlaying, was: Option<&NowPlaying>) -> Result<()> {
        let s = &self.system;
        s.SetIsEnabled(true)?;
        s.SetIsPlayEnabled(true)?;
        s.SetIsPauseEnabled(true)?;
        s.SetIsStopEnabled(true)?;
        s.SetIsNextEnabled(now.next)?;
        s.SetIsPreviousEnabled(now.previous)?;
        s.SetIsFastForwardEnabled(!now.music)?;
        s.SetIsRewindEnabled(!now.music)?;
        s.SetPlaybackStatus(if now.paused { MediaPlaybackStatus::Paused } else { MediaPlaybackStatus::Playing })?;
        let named = |n: &NowPlaying| (n.music, n.title.clone(), n.subtitle.clone());
        if was.map(named) == Some(named(now)) {
            return Ok(());
        }
        let text = s.DisplayUpdater()?;
        text.ClearAll()?;
        if now.music {
            text.SetType(MediaPlaybackType::Music)?;
            text.MusicProperties()?.SetTitle(&now.title.as_str().into())?;
            text.MusicProperties()?.SetArtist(&now.subtitle.as_str().into())?;
        } else {
            text.SetType(MediaPlaybackType::Video)?;
            text.VideoProperties()?.SetTitle(&now.title.as_str().into())?;
            text.VideoProperties()?.SetSubtitle(&now.subtitle.as_str().into())?;
        }
        text.Update()
    }

    fn clear(&self) -> Result<()> {
        self.system.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;
        self.system.DisplayUpdater()?.ClearAll()?;
        self.system.DisplayUpdater()?.Update()?;
        self.system.SetIsEnabled(false)
    }
}

/// The app's key for a button.
fn key_of(button: Button) -> Option<Key> {
    Some(match button {
        Button::Play => Key::Play,
        Button::Pause => Key::Pause,
        Button::Stop => Key::Stop,
        Button::Next => Key::Next,
        Button::Previous => Key::Previous,
        Button::FastForward => Key::FastForward,
        Button::Rewind => Key::Rewind,
        Button::ChannelUp => Key::ChannelUp,
        Button::ChannelDown => Key::ChannelDown,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_shown_is_a_key() {
        for (button, key) in [
            (Button::Play, Key::Play),
            (Button::Pause, Key::Pause),
            (Button::Stop, Key::Stop),
            (Button::Next, Key::Next),
            (Button::Previous, Key::Previous),
            (Button::FastForward, Key::FastForward),
            (Button::Rewind, Key::Rewind),
        ] {
            assert_eq!(key_of(button), Some(key));
        }
        assert_eq!(key_of(Button::Record), None);
    }
}
