import { useState } from "react";
import { Link } from "react-router";
import { CircleCheck, CircleDot, FolderOpen, FolderTree, HardDriveDownload, ListVideo, Save, SlidersHorizontal, Tv2, Waypoints } from "lucide-react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "@/api/client";
import { useLibraries, useUsers } from "@/api/hooks";
import {
  recordingError,
  useCheckRecordingsFolder,
  useLiveSettings,
  useLiveSources,
  useRecordingsSpace,
  useSaveLiveSettings,
  type FolderCheck,
  type LiveSettings,
} from "@/api/livetv";
import { FolderPicker } from "@/components/FolderPicker";
import { useToast } from "@/components/Toast";
import { Badge, Button, buttonClass, EmptyState, PageSpinner, Select, TextInput, Toggle } from "@/components/ui";
import { formatBytes } from "@/lib/format";
import { cn } from "@/lib/cn";
import { useDocumentTitle, useLocalStorage } from "@/lib/hooks";
import { Groups } from "./livetv/Groups";
import { Lineup } from "./livetv/Lineup";
import { Sources } from "./livetv/Sources";
import { Group, Note, Row } from "./SettingsForm";

type Tab = "sources" | "groups" | "channels" | "options" | "recording";

const TABS: { key: Tab; icon: typeof Tv2 }[] = [
  { key: "sources", icon: Waypoints },
  { key: "groups", icon: FolderTree },
  { key: "channels", icon: ListVideo },
  { key: "options", icon: SlidersHorizontal },
  { key: "recording", icon: CircleDot },
];

/** The tabs open before there's a source: the settings themselves. */
const WITHOUT_SOURCES: Tab[] = ["sources", "options", "recording"];

/** Settings → Live TV: where channels come from, which show, and how they play. */
export function LiveTvSettings() {
  const { t } = useTranslation("livetv");
  useDocumentTitle(t("settingsTitle"));
  const [tab, setTab] = useLocalStorage<Tab>("pley.settings.live.tab", "sources");
  const sources = useLiveSources();
  const hasSources = (sources.data?.length ?? 0) > 0;
  return (
    <div className="space-y-5 pb-20">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold">{t("liveTv")}</h2>
          <p className="text-sm text-muted">{t("settings.intro")}</p>
        </div>
        {hasSources ? (
          <Link to="/live" className={buttonClass("outline", "sm")}>
            <Tv2 className="size-4" /> {t("settings.openLiveTv")}
          </Link>
        ) : null}
      </div>
      <div role="tablist" aria-label={t("settingsTitle")} className="scrollbar-none flex gap-1 overflow-x-auto border-b border-border">
        {TABS.map(({ key, icon: Icon }) => (
          <button
            key={key}
            role="tab"
            aria-selected={tab === key}
            onClick={() => setTab(key)}
            disabled={!WITHOUT_SOURCES.includes(key) && !hasSources}
            className={cn(
              "-mb-px flex h-10 items-center gap-2 border-b-2 px-3 text-sm font-medium transition-colors disabled:opacity-40",
              tab === key ? "border-accent text-fg" : "border-transparent text-muted hover:text-fg",
            )}
          >
            <Icon className={cn("size-4", tab === key ? "text-accent" : "text-subtle")} />
            {t(`settings.tabs.${key}`)}
            {key === "recording" ? <Badge tone="info">{t("settings.options.beta")}</Badge> : null}
          </button>
        ))}
      </div>
      <div role="tabpanel">
        {tab === "sources" || (!WITHOUT_SOURCES.includes(tab) && !hasSources) ? (
          <Sources />
        ) : tab === "groups" ? (
          <Groups />
        ) : tab === "channels" ? (
          <Lineup />
        ) : (
          <Options part={tab === "recording" ? "recording" : "options"} />
        )}
      </div>
    </div>
  );
}

/** The most lines a transcoded channel has; null: as many as it's sent with. */
const HEIGHTS: (number | null)[] = [null, 1080, 720, 480];

/** The Options and Recording tabs: two parts of one form, saved alike. */
function Options({ part }: { part: "options" | "recording" }) {
  const { t } = useTranslation(["livetv", "common"]);
  const settings = useLiveSettings();
  if (settings.isPending) return <PageSpinner />;
  if (settings.isError) {
    return (
      <EmptyState
        title={t("settings.options.couldntLoad")}
        description={errorMessage(settings.error)}
        action={<Button onClick={() => void settings.refetch()}>{t("common:actions.retry")}</Button>}
      />
    );
  }
  return <OptionsForm key={`${part}:${JSON.stringify(settings.data)}`} part={part} saved={settings.data} />;
}

function OptionsForm({ part, saved }: { part: "options" | "recording"; saved: LiveSettings }) {
  const { t } = useTranslation(["livetv", "common"]);
  const save = useSaveLiveSettings();
  const toast = useToast();
  const [form, setForm] = useState(saved);
  const set = <K extends keyof LiveSettings>(key: K, value: LiveSettings[K]) => setForm((f) => ({ ...f, [key]: value }));
  const dirty = JSON.stringify(form) !== JSON.stringify(saved);
  return (
    <form
      className="space-y-5"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate(form, { onSuccess: () => toast.success(t("settings.options.saved")), onError: (err) => toast.error(recordingError(err)) });
      }}
    >
      {part === "recording" ? <RecordingOptions form={form} saved={saved} set={set} /> : null}

      {part === "options" ? (
        <>
          <Group title={t("settings.options.whoWatches")} description={t("settings.options.whoWatchesHint")}>
            <Row label={t("settings.options.openTo")} htmlFor="live-access">
              <Select id="live-access" value={form.access} onChange={(e) => set("access", e.target.value as LiveSettings["access"])} className="w-full">
                <option value="everyone">{t("settings.options.everyone")}</option>
                <option value="home">{t("settings.options.homeUsers")}</option>
                <option value="admins">{t("settings.options.adminsOnly")}</option>
              </Select>
              {form.access === "home" ? <Note>{t("settings.options.homeNote")}</Note> : null}
            </Row>
            <Row label={t("settings.options.ageLimited")} hint={t("settings.options.ageLimitedHint")}>
              <Toggle
                checked={form.age_limited}
                onChange={(v) => set("age_limited", v)}
                label={t("settings.options.ageLimitedToggle")}
                disabled={form.access === "admins"}
              />
            </Row>
            <People form={form} set={set} />
          </Group>

          <Group title={t("settings.options.playing")} description={t("settings.options.playingHint")}>
            <Row label={t("settings.options.deinterlace")} hint={t("settings.options.deinterlaceHint")}>
              <Toggle checked={form.deinterlace} onChange={(v) => set("deinterlace", v)} label={t("settings.options.deinterlaceToggle")} />
            </Row>
            <Row label={t("settings.options.transcoded")} hint={t("settings.options.transcodedHint")} htmlFor="live-height">
              <Select
                id="live-height"
                value={String(form.max_height ?? "")}
                onChange={(e) => set("max_height", e.target.value ? Number(e.target.value) : null)}
                className="w-full"
              >
                {HEIGHTS.map((h) => (
                  <option key={h ?? "source"} value={h ?? ""}>
                    {h ? `${h}p` : t("settings.options.asSent")}
                  </option>
                ))}
              </Select>
              <Note>{t("settings.options.h264Note")}</Note>
            </Row>
          </Group>

          <Group title={t("settings.options.channelsAndGuide")}>
            <Row label={t("settings.options.readEvery")} htmlFor="live-refresh">
              <Select id="live-refresh" value={form.refresh_hours} onChange={(e) => set("refresh_hours", Number(e.target.value))} className="w-full">
                {[3, 6, 12, 24, 48, 168].map((h) => (
                  <option key={h} value={h}>
                    {h === 168
                      ? t("settings.options.everyWeek")
                      : h === 24
                        ? t("settings.options.everyDay")
                        : h === 48
                          ? t("settings.options.everyTwoDays")
                          : t("settings.options.everyHours", { count: h })}
                  </option>
                ))}
              </Select>
            </Row>
            <Row label={t("settings.options.hideOffline")} hint={t("settings.options.hideOfflineHint")}>
              <Toggle checked={form.hide_offline} onChange={(v) => set("hide_offline", v)} label={t("settings.options.hideOffline")} />
            </Row>
            <Row label={t("settings.options.guideDays")} htmlFor="live-days">
              <Select id="live-days" value={form.guide_days} onChange={(e) => set("guide_days", Number(e.target.value))} className="w-full">
                {[1, 2, 3, 5, 7, 10, 14].map((d) => (
                  <option key={d} value={d}>
                    {t("settings.options.days", { count: d })}
                  </option>
                ))}
              </Select>
            </Row>
          </Group>
        </>
      ) : null}

      <div className={cn("flex justify-end", (dirty || save.isPending) && "sticky bottom-4 z-10")}>
        <div className="flex items-center gap-3 rounded-lg border border-border bg-surface-2/95 px-3 py-2 shadow-xl backdrop-blur">
          {dirty ? <span className="text-xs text-muted">{t("settings.options.unsaved")}</span> : null}
          <Button variant="ghost" size="sm" disabled={!dirty || save.isPending} onClick={() => setForm(saved)}>
            {t("common:actions.reset")}
          </Button>
          <Button type="submit" variant="primary" size="sm" icon={<Save className="size-4" />} loading={save.isPending} disabled={!dirty}>
            {t("common:actions.save")}
          </Button>
        </div>
      </div>
    </form>
  );
}

/** Each person's own access, whatever "Open to" says: as the rule says, always, or never. */
function People({
  form,
  set,
}: {
  form: LiveSettings;
  set: <K extends keyof LiveSettings>(key: K, value: LiveSettings[K]) => void;
}) {
  const { t } = useTranslation("livetv");
  const users = useUsers();
  const people = (users.data ?? []).filter((u) => !u.is_admin);
  if (!people.length) return null;
  const choice = (id: number) => (form.allowed_users.includes(id) ? "always" : form.denied_users.includes(id) ? "never" : "rule");
  const choose = (id: number, value: string) => {
    set("allowed_users", value === "always" ? [...form.allowed_users.filter((x) => x !== id), id] : form.allowed_users.filter((x) => x !== id));
    set("denied_users", value === "never" ? [...form.denied_users.filter((x) => x !== id), id] : form.denied_users.filter((x) => x !== id));
  };
  return (
    <Row label={t("settings.options.people")} hint={t("settings.options.peopleHint")}>
      <ul className="divide-y divide-border/60 rounded-lg border border-border">
        {people.map((u) => (
          <li key={u.id} className="flex items-center gap-3 px-3 py-2">
            <span className="min-w-0 flex-1 truncate text-sm">
              {u.name}
              {!u.home ? <span className="ml-2 text-xs text-subtle">{t("settings.options.notInHome")}</span> : null}
            </span>
            <Select value={choice(u.id)} onChange={(e) => choose(u.id, e.target.value)} aria-label={t("settings.options.personAccess", { name: u.name })} className="h-8 w-36 text-sm">
              <option value="rule">{t("settings.options.asOpenTo")}</option>
              <option value="always">{t("settings.options.always")}</option>
              <option value="never">{t("settings.options.never")}</option>
            </Select>
          </li>
        ))}
      </ul>
    </Row>
  );
}

/** Free space kept on a recording's disk, in GB. */
const FREE_GB = [0, 5, 10, 20, 50, 100, 200, 500];
/** The most recordings take, in GB; 0: no limit. */
const MAX_GB = [0, 50, 100, 250, 500, 1000, 2000, 4000];
/** Days recordings are kept; 0: always. */
const KEEP_DAYS = [0, 7, 14, 30, 60, 90, 180, 365];

/** `list`, with `value` among it when it isn't. */
const withValue = (list: number[], value: number) => (list.includes(value) ? list : [...list, value].sort((a, b) => a - b));

/** Recording on or off, who records, where recordings go, and the space and days they're given. */
function RecordingOptions({
  form,
  saved,
  set,
}: {
  form: LiveSettings;
  saved: LiveSettings;
  set: <K extends keyof LiveSettings>(key: K, value: LiveSettings[K]) => void;
}) {
  const { t } = useTranslation("livetv");
  const libraries = useLibraries().data ?? [];
  const shows = libraries.filter((l) => l.kind === "shows");
  const movies = libraries.filter((l) => l.kind === "movies");
  const library = (value: string) => (value ? Number(value) : null);
  const on = form.recording_enabled;
  return (
    <Group title={t("settings.options.recording")} description={t("settings.options.recordingHint")}>
      <Row
        label={t("settings.options.recordLiveTv")}
        hint={t("settings.options.recordLiveTvHint")}
        htmlFor="live-recording-on"
      >
        <Toggle id="live-recording-on" checked={on} onChange={(v) => set("recording_enabled", v)} label={t("settings.options.recordLiveTv")} />
        {!on && saved.recording_enabled ? <Note>{t("settings.options.recordingOffNote")}</Note> : null}
      </Row>
      <Row label={t("settings.options.whoRecords")} htmlFor="live-recording">
        <Select
          id="live-recording"
          value={form.recording}
          onChange={(e) => set("recording", e.target.value as LiveSettings["recording"])}
          className="w-full"
          disabled={!on || (form.access === "admins" && form.allowed_users.length === 0)}
        >
          <option value="everyone">{t("settings.options.everyoneWhoWatches")}</option>
          <option value="home">{t("settings.options.homeUsers")}</option>
          <option value="admins">{t("settings.options.adminsOnly")}</option>
        </Select>
        {on && form.access === "admins" && form.allowed_users.length > 0 ? <Note>{t("settings.options.whoRecordsAllowedNote")}</Note> : null}
      </Row>
      <Row label={t("settings.options.tvLibrary")} hint={t("settings.options.tvLibraryHint")} htmlFor="live-tv-library">
        <Select
          id="live-tv-library"
          value={String(form.recordings_tv_library ?? "")}
          onChange={(e) => set("recordings_tv_library", library(e.target.value))}
          className="w-full"
        >
          <option value="">{t("settings.options.noLibrary")}</option>
          {shows.map((l) => (
            <option key={l.id} value={l.id}>
              {l.name}
            </option>
          ))}
        </Select>
      </Row>
      <Row label={t("settings.options.movieLibrary")} hint={t("settings.options.movieLibraryHint")} htmlFor="live-movie-library">
        <Select
          id="live-movie-library"
          value={String(form.recordings_movie_library ?? "")}
          onChange={(e) => set("recordings_movie_library", library(e.target.value))}
          className="w-full"
        >
          <option value="">{t("settings.options.noLibrary")}</option>
          {movies.map((l) => (
            <option key={l.id} value={l.id}>
              {l.name}
            </option>
          ))}
        </Select>
        {on && form.recordings_tv_library == null && form.recordings_movie_library == null ? <Note>{t("settings.options.noLibraryNote")}</Note> : null}
      </Row>
      <RecordingsFolder form={form} set={set} />
      <Row label={t("settings.options.keepFree")} hint={t("settings.options.keepFreeHint")} htmlFor="live-free">
        <Select id="live-free" value={form.recordings_min_free_gb} onChange={(e) => set("recordings_min_free_gb", Number(e.target.value))} className="w-full">
          {withValue(FREE_GB, form.recordings_min_free_gb).map((gb) => (
            <option key={gb} value={gb}>
              {gb === 0 ? t("settings.options.anyFree") : t("settings.options.gigabytes", { count: gb })}
            </option>
          ))}
        </Select>
      </Row>
      <Row label={t("settings.options.mostSpace")} hint={t("settings.options.mostSpaceHint")} htmlFor="live-max">
        <Select id="live-max" value={form.recordings_max_gb} onChange={(e) => set("recordings_max_gb", Number(e.target.value))} className="w-full">
          {withValue(MAX_GB, form.recordings_max_gb).map((gb) => (
            <option key={gb} value={gb}>
              {gb === 0 ? t("settings.options.noLimit") : t("settings.options.gigabytes", { count: gb })}
            </option>
          ))}
        </Select>
      </Row>
      <Row label={t("settings.options.keepFor")} hint={t("settings.options.keepForHint")} htmlFor="live-keep">
        <Select id="live-keep" value={form.recordings_keep_days} onChange={(e) => set("recordings_keep_days", Number(e.target.value))} className="w-full">
          {withValue(KEEP_DAYS, form.recordings_keep_days).map((d) => (
            <option key={d} value={d}>
              {d === 0 ? t("settings.options.keepAlways") : t("settings.options.days", { count: d })}
            </option>
          ))}
        </Select>
      </Row>
      <Row label={t("settings.options.makeRoom")} hint={t("settings.options.makeRoomHint")} htmlFor="live-make-room">
        <Toggle id="live-make-room" checked={form.recordings_make_room} onChange={(v) => set("recordings_make_room", v)} label={t("settings.options.makeRoom")} />
      </Row>
      {saved.recording_enabled || saved.recordings_tv_library != null || saved.recordings_movie_library != null ? <SpaceRow /> : null}
    </Group>
  );
}

/** Where recordings go: each library's first folder, or a folder of their own, checked for writing. */
function RecordingsFolder({
  form,
  set,
}: {
  form: LiveSettings;
  set: <K extends keyof LiveSettings>(key: K, value: LiveSettings[K]) => void;
}) {
  const { t } = useTranslation("livetv");
  const [picking, setPicking] = useState(false);
  const check = useCheckRecordingsFolder();
  const folder = form.recordings_folder;
  const run = (path: string | null) =>
    check.mutate({ path, tv_library: form.recordings_tv_library, movie_library: form.recordings_movie_library });
  const choose = (path: string | null) => {
    set("recordings_folder", path);
    check.reset();
    if (path) run(path);
  };
  // What was checked is shown while it is what the form says.
  const asked = check.variables;
  const found =
    check.data &&
    asked?.path === folder &&
    asked.tv_library === form.recordings_tv_library &&
    asked.movie_library === form.recordings_movie_library
      ? check.data
      : null;
  const results = found ? (found.folder ? [found.folder] : found.libraries) : [];
  return (
    <Row label={t("settings.options.folder")} hint={t("settings.options.folderHint")} htmlFor="live-folder">
      <div className="space-y-2">
        <TextInput
          id="live-folder"
          value={folder ?? ""}
          placeholder={t("settings.options.folderNone")}
          onChange={(e) => {
            set("recordings_folder", e.target.value.trim() ? e.target.value : null);
            check.reset();
          }}
          className="font-mono text-xs"
          spellCheck={false}
          autoCapitalize="off"
        />
        <div className="flex flex-wrap gap-2">
          <Button size="sm" variant="outline" icon={<FolderOpen className="size-4" />} onClick={() => setPicking(true)}>
            {t("settings.options.browse")}
          </Button>
          <Button size="sm" variant="ghost" icon={<HardDriveDownload className="size-4" />} loading={check.isPending} onClick={() => run(folder)}>
            {t("settings.options.checkFolder")}
          </Button>
          {folder ? (
            <Button size="sm" variant="ghost" onClick={() => choose(null)}>
              {t("settings.options.useLibraryFolders")}
            </Button>
          ) : null}
        </div>
        <div role="status" aria-live="polite" className="space-y-2">
          {check.isError ? <Note notice>{errorMessage(check.error)}</Note> : null}
          {found && results.length === 0 ? <Note>{t("settings.options.noLibraryNote")}</Note> : null}
          {results.map((r) => (
            <FolderResult key={r.path} result={r} />
          ))}
        </div>
      </div>
      <FolderPicker
        open={picking}
        onClose={() => setPicking(false)}
        initialPath={folder}
        onSelect={(path) => {
          setPicking(false);
          choose(path);
        }}
      />
    </Row>
  );
}

/** What a folder check found: writable and its space, or why not and what to change. */
function FolderResult({ result: r }: { result: FolderCheck }) {
  const { t } = useTranslation("livetv");
  const space =
    r.free_bytes != null
      ? r.total_bytes
        ? t("settings.options.freeOf", { free: formatBytes(r.free_bytes), total: formatBytes(r.total_bytes) })
        : t("settings.options.freeOnly", { free: formatBytes(r.free_bytes) })
      : t("settings.options.freeUnknown");
  if (r.writable && !r.problem) {
    return (
      <p className="flex items-start gap-1.5 text-xs text-fg/80">
        <CircleCheck className="mt-px size-3.5 shrink-0 text-success" />
        <span>
          <span className="break-all font-mono">{r.path}</span> · {r.will_create ? t("settings.options.folderMade") : t("settings.options.folderWritable")} · {space}
        </span>
      </p>
    );
  }
  return (
    <div className="space-y-1">
      <Note notice>
        <span className="break-all font-mono">{r.path}</span> · {t(`settings.options.folderProblems.${r.problem ?? "write_failed"}`)}
      </Note>
      {r.hint ? <p className="pl-5 text-xs text-subtle">{t(`settings.options.folderHints.${r.hint}`)}</p> : null}
    </div>
  );
}

/** The space recordings take, against the most they may, and what each disk has free. */
function SpaceRow() {
  const { t } = useTranslation("livetv");
  const space = useRecordingsSpace().data;
  if (!space) return null;
  const share = space.max_bytes ? Math.min(1, space.used_bytes / space.max_bytes) : null;
  return (
    <Row label={t("settings.options.space")}>
      <div className="space-y-1.5 text-xs text-muted">
        <p className="tabular-nums text-fg/80">
          {space.max_bytes
            ? t("settings.options.usedOf", { used: formatBytes(space.used_bytes), most: formatBytes(space.max_bytes) })
            : t("settings.options.used", { used: formatBytes(space.used_bytes) })}{" "}
          · {t("recordings.count", { count: space.recordings })}
        </p>
        {share != null ? (
          <div className="h-1.5 overflow-hidden rounded-full bg-surface-3" role="presentation">
            <div className={cn("h-full rounded-full", share >= 0.9 ? "bg-warning" : "bg-accent")} style={{ width: `${share * 100}%` }} />
          </div>
        ) : null}
        {space.folders.map((f) => (
          <p key={f.path} className="tabular-nums">
            <span className="break-all font-mono">{f.path}</span> ·{" "}
            {f.free_bytes != null
              ? f.total_bytes
                ? t("settings.options.freeOf", { free: formatBytes(f.free_bytes), total: formatBytes(f.total_bytes) })
                : t("settings.options.freeOnly", { free: formatBytes(f.free_bytes) })
              : t("settings.options.freeUnknown")}
          </p>
        ))}
      </div>
    </Row>
  );
}
