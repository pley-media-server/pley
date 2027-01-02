import { useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { Gauge, Save } from "lucide-react";
import { errorMessage } from "@/api/client";
import { useSaveSettings, useSettings, useSystemInfo, useTestUpload, useUpload } from "@/api/hooks";
import type { Settings } from "@/api/types";
import { useToast } from "@/components/Toast";
import { Button, Card, TextInput, Toggle } from "@/components/ui";
import { formatAgo, formatBitrate } from "@/lib/format";
import { useOnChange } from "@/lib/hooks";
import { Note, Row } from "./SettingsForm";
import { kbpsOf, mbpsOf, suggestedKbps } from "./mbps";

interface Form {
  on: boolean;
  /** As typed, in Mbps; empty: none. */
  upload: string;
  stream: string;
}

const formOf = (s: Settings): Form => ({
  on: s.upload_management ?? false,
  upload: mbpsOf(s.max_upload_kbps),
  stream: mbpsOf(s.max_remote_stream_kbps),
});

/**
 * What people watching away from home may take of the server's upload
 * (Settings → Network): shared between them as they come and go, and the
 * most for one stream. A speed test measures the upload to share.
 */
export function UploadSection() {
  const { t } = useTranslation(["settings", "common"]);
  const settings = useSettings();
  const system = useSystemInfo();
  const save = useSaveSettings();
  const upload = useUpload();
  const test = useTestUpload();
  const toast = useToast();
  const [form, setForm] = useState<Form | null>(() => (settings.data ? formOf(settings.data) : null));
  useOnChange(settings.data, (data) => {
    if (data) setForm(formOf(data));
  });

  const result = upload.data?.test;
  const suggested = result?.last ? suggestedKbps(result.last.kbps) : null;
  // A test that ends with nothing typed fills its answer in.
  useOnChange(result?.running ?? false, (running) => {
    if (!running && !result?.error && suggested) setForm((f) => (f && !f.upload.trim() ? { ...f, upload: mbpsOf(suggested) } : f));
  });

  // A server from before the setting.
  if (!form || settings.data?.upload_management === undefined) return null;

  const uploadKbps = kbpsOf(form.upload);
  const streamKbps = kbpsOf(form.stream);
  const needsUpload = form.on && uploadKbps === 0;
  const changes: Partial<Settings> = {};
  if (form.on !== settings.data.upload_management) changes.upload_management = form.on;
  if (uploadKbps !== null && uploadKbps !== settings.data.max_upload_kbps) changes.max_upload_kbps = uploadKbps;
  if (streamKbps !== null && streamKbps !== settings.data.max_remote_stream_kbps) changes.max_remote_stream_kbps = streamKbps;
  const invalid = uploadKbps === null || streamKbps === null || needsUpload;
  const dirty = Object.keys(changes).length > 0 || uploadKbps === null || streamKbps === null;
  const testing = test.isPending || (result?.running ?? false);

  const onSave = () => {
    if (invalid || !dirty) return;
    save.mutate(changes, {
      onSuccess: () => toast.success(t("common:states.saved")),
      onError: (e) => toast.error(errorMessage(e)),
    });
  };
  // Its own: the network settings' form isn't saved by it.
  const onEnter = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") {
      e.preventDefault();
      onSave();
    }
  };
  const field = (id: string, key: "upload" | "stream", label: string, placeholder: string) => (
    <div className="flex items-center gap-2">
      <TextInput
        id={id}
        inputMode="decimal"
        autoComplete="off"
        aria-label={label}
        placeholder={placeholder}
        value={form[key]}
        onChange={(e) => setForm({ ...form, [key]: e.target.value })}
        onKeyDown={onEnter}
        className="w-28"
      />
      <span className="text-sm text-muted">{t("upload.mbps")}</span>
    </div>
  );

  const transcoder = system.data?.transcoder;
  const fixedQuality = transcoder && !transcoder.available ? "noFfmpeg" : settings.data.transcode_video === false ? "noTranscoding" : null;

  return (
    <Card className="space-y-5">
      <div>
        <h3 className="text-base font-semibold">{t("upload.title")}</h3>
        <p className="mt-0.5 text-sm text-muted">{t("upload.description")}</p>
      </div>
      <Row label={t("upload.manage")} hint={t("upload.manageHint")}>
        <Toggle checked={form.on} onChange={(on) => setForm({ ...form, on })} label={t("upload.manage")} />
      </Row>
      <Row label={t("upload.max")} htmlFor="max-upload" hint={t("upload.maxHint")}>
        <div className="flex flex-wrap items-center gap-3">
          {field("max-upload", "upload", t("upload.max"), t("upload.notSet"))}
          <Button
            size="sm"
            variant="outline"
            icon={<Gauge className="size-4" />}
            loading={testing}
            onClick={() => test.mutate(undefined, { onError: (e) => toast.error(errorMessage(e)) })}
          >
            {t("upload.test")}
          </Button>
        </div>
        <div role="status" className="mt-1.5 space-y-1 text-xs text-subtle">
          {testing ? (
            <p>{t("upload.testing")}</p>
          ) : result?.error ? (
            <p className="text-danger">{t("upload.testFailed", { reason: result.error })}</p>
          ) : result?.last && suggested ? (
            <p>
              {t("upload.measured", { speed: formatBitrate(result.last.kbps * 1000), ago: formatAgo(result.last.at / 1000) })}{" "}
              {uploadKbps !== suggested ? (
                <button type="button" className="text-accent hover:underline" onClick={() => setForm({ ...form, upload: mbpsOf(suggested) })}>
                  {t("upload.use", { speed: formatBitrate(suggested * 1000) })}
                </button>
              ) : null}
            </p>
          ) : (
            <p>{t("upload.testHint")}</p>
          )}
        </div>
        {needsUpload ? <Note notice>{t("upload.needsMax")}</Note> : uploadKbps === null ? <Note notice>{t("upload.range")}</Note> : null}
      </Row>
      <Row label={t("upload.stream")} htmlFor="max-remote-stream" hint={t("upload.streamHint")}>
        {field("max-remote-stream", "stream", t("upload.stream"), t("upload.noLimit"))}
        {streamKbps === null ? <Note notice>{t("upload.range")}</Note> : null}
      </Row>
      {fixedQuality ? (
        <Note notice>
          <Trans
            t={t}
            i18nKey={`upload.${fixedQuality}`}
            components={{ transcoder: <Link to="/settings/transcoder" className="text-accent hover:underline" /> }}
          />
        </Note>
      ) : null}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-xs text-subtle">
          {upload.data?.streams
            ? t("upload.now", { count: upload.data.streams, speed: formatBitrate(Math.max(upload.data.used_kbps, 1) * 1000) })
            : t("upload.nobody")}{" "}
          {t("upload.perUser")}
        </p>
        <Button size="sm" variant="primary" icon={<Save className="size-4" />} loading={save.isPending} disabled={!dirty || invalid} onClick={onSave}>
          {t("common:actions.save")}
        </Button>
      </div>
    </Card>
  );
}
