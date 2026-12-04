import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useQueryClient } from "@tanstack/react-query";
import { markGlyph } from "pley-placeholder";
import { errorMessage } from "@/api/client";
import {
  invalidateWatchState,
  useHideSpoilers,
  useLibraries,
  useSaveSettings,
  useSearch,
  useSettings,
  useSpoilerTitles,
  useUpdateLibrary,
} from "@/api/hooks";
import type { ItemSummary, Settings } from "@/api/types";
import { Artwork } from "@/components/Artwork";
import { hidesSpoilers, LibrarySpoilersSelect } from "@/components/LibrarySpoilers";
import { LibraryIcon } from "@/components/Sidebar";
import { ShushIcon } from "@/components/ShushIcon";
import { useToast } from "@/components/Toast";
import { Button, Card, EmptyState, PageSpinner, Select, Spinner, TextInput, Toggle } from "@/components/ui";
import { useDebouncedValue, useDocumentTitle } from "@/lib/hooks";
import { posterCandidates } from "@/lib/images";
import { itemUrl } from "@/lib/urls";
import { Group, Row } from "./SettingsForm";

/** The days a new title can stay hidden for; a value saved otherwise is offered too. */
const DAYS = [1, 3, 7, 14, 30, 90];

type SpoilerSettings = Pick<Settings, "spoilers" | "spoilers_new_episodes" | "spoilers_new_movies" | "spoilers_new_days">;

/**
 * Settings → Spoilers: whether Pley hides spoilers at all, which new titles
 * hide theirs and for how long, and the shows and movies hidden by hand.
 * Each change saves at once.
 */
export function SpoilersSettings() {
  const { t } = useTranslation(["settings", "common"]);
  useDocumentTitle(t("spoilers.title"));
  const settings = useSettings();
  const save = useSaveSettings();
  const qc = useQueryClient();
  const toast = useToast();

  if (settings.isPending) return <PageSpinner />;
  const data = settings.data;
  if (!data || data.spoilers === undefined) {
    return (
      <EmptyState
        title={t("form.couldntLoad")}
        description={settings.isError ? errorMessage(settings.error) : undefined}
        action={<Button onClick={() => void settings.refetch()}>{t("common:actions.retry")}</Button>}
      />
    );
  }

  const set = (patch: Partial<SpoilerSettings>) =>
    save.mutate(patch, {
      onSuccess: () => {
        toast.success(t("common:states.saved"));
        // What every title shows may have changed.
        invalidateWatchState(qc);
      },
      onError: (e) => toast.error(errorMessage(e)),
    });
  const on = data.spoilers;
  const days = data.spoilers_new_days ?? 7;

  return (
    <div className="space-y-5 pb-10">
      <div>
        <h2 className="text-lg font-semibold">{t("spoilers.title")}</h2>
        <p className="text-sm text-muted">{t("spoilers.description")}</p>
      </div>

      <Card>
        <Row label={t("spoilers.on")} hint={t("spoilers.onHint")}>
          <Toggle checked={on} disabled={save.isPending} onChange={(v) => set({ spoilers: v })} label={t("spoilers.on")} />
        </Row>
      </Card>

      <Group title={t("spoilers.new.title")} description={t("spoilers.new.description")}>
        <Row label={t("spoilers.new.episodes")} hint={t("spoilers.new.episodesHint")}>
          <Toggle
            checked={!!data.spoilers_new_episodes}
            disabled={!on || save.isPending}
            onChange={(v) => set({ spoilers_new_episodes: v })}
            label={t("spoilers.new.episodes")}
          />
        </Row>
        <Row label={t("spoilers.new.movies")} hint={t("spoilers.new.moviesHint")}>
          <Toggle
            checked={!!data.spoilers_new_movies}
            disabled={!on || save.isPending}
            onChange={(v) => set({ spoilers_new_movies: v })}
            label={t("spoilers.new.movies")}
          />
        </Row>
        <Row label={t("spoilers.new.days")} hint={t("spoilers.new.daysHint")} htmlFor="spoilers-new-days">
          <Select
            id="spoilers-new-days"
            value={days}
            // Libraries that hide their new titles go by it too.
            disabled={!on || save.isPending}
            onChange={(e) => set({ spoilers_new_days: Number(e.target.value) })}
            className="w-40"
          >
            {[...new Set([...DAYS, days])]
              .sort((a, b) => a - b)
              .map((n) => (
                <option key={n} value={n}>
                  {t("spoilers.new.dayCount", { count: n })}
                </option>
              ))}
          </Select>
        </Row>
      </Group>

      <Group title={t("spoilers.libraries.title")} description={t("spoilers.libraries.description")}>
        <Libraries />
      </Group>

      <Group title={t("spoilers.titles.title")} description={t("spoilers.titles.description")}>
        <HiddenTitles />
      </Group>
    </div>
  );
}

/** Each movie and show library's choice, as its settings have it (Settings → Libraries). */
function Libraries() {
  const { t } = useTranslation(["settings", "common"]);
  const libraries = useLibraries();
  const update = useUpdateLibrary();
  const toast = useToast();
  const video = (libraries.data ?? []).filter((l) => hidesSpoilers(l.kind) && l.spoilers !== undefined);
  if (libraries.isPending) return <Spinner />;
  if (!video.length) return <p className="text-sm text-muted">{t("spoilers.libraries.none")}</p>;
  return (
    <div className="space-y-3">
      {video.map((library) => (
        <Row
          key={library.id}
          htmlFor={`spoilers-library-${library.id}`}
          label={
            <span className="inline-flex items-center gap-2">
              <LibraryIcon kind={library.kind} className="size-4 text-subtle" />
              {library.name}
            </span>
          }
        >
          <LibrarySpoilersSelect
            id={`spoilers-library-${library.id}`}
            value={library.spoilers ?? "default"}
            onChange={(spoilers) =>
              update.mutate(
                { id: library.id, spoilers },
                {
                  onSuccess: () => toast.success(t("common:states.saved")),
                  onError: (e) => toast.error(errorMessage(e)),
                },
              )
            }
          />
        </Row>
      ))}
    </div>
  );
}

/** The shows and movies hidden by hand, and a search to add one. */
function HiddenTitles() {
  const { t } = useTranslation(["settings", "item", "common"]);
  const titles = useSpoilerTitles();
  const hide = useHideSpoilers();
  const toast = useToast();
  const [query, setQuery] = useState("");
  const q = useDebouncedValue(query, 250);
  const search = useSearch(q, 20);

  const change = (item: ItemSummary, hidden: boolean) =>
    hide.mutate(
      { id: item.id, hidden },
      {
        onSuccess: () => {
          toast.success(t(hidden ? "item:spoilers.hiddenFor" : "item:spoilers.shownFor", { title: item.title }));
          if (hidden) setQuery("");
        },
        onError: (e) => toast.error(errorMessage(e)),
      },
    );

  const hidden = titles.data ?? [];
  const hiddenIds = new Set(hidden.map((i) => i.id));
  const matches = (search.data?.items ?? [])
    .filter((i) => (i.kind === "show" || i.kind === "movie") && !hiddenIds.has(i.id))
    .slice(0, 6);
  const busy = (item: ItemSummary) => hide.isPending && hide.variables?.id === item.id;

  return (
    <div className="space-y-4">
      <div>
        <TextInput
          type="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("spoilers.titles.searchPlaceholder")}
          aria-label={t("spoilers.titles.search")}
        />
        {q.trim() ? (
          search.isPending ? (
            <Spinner className="mt-3" />
          ) : matches.length ? (
            <ul className="mt-2 divide-y divide-border rounded-md border border-border px-3">
              {matches.map((item) => (
                <TitleRow key={item.id} item={item}>
                  <Button size="sm" variant="outline" icon={<ShushIcon />} loading={busy(item)} onClick={() => change(item, true)}>
                    {t("item:spoilers.hide")}
                  </Button>
                </TitleRow>
              ))}
            </ul>
          ) : (
            <p className="mt-2 text-sm text-muted">{t("spoilers.titles.noMatch")}</p>
          )
        ) : null}
      </div>

      {titles.isPending ? (
        <Spinner />
      ) : titles.isError ? (
        <p role="alert" className="text-sm text-danger">
          {t("spoilers.titles.couldntLoad")}: {errorMessage(titles.error)}
        </p>
      ) : hidden.length ? (
        <ul className="divide-y divide-border" aria-label={t("spoilers.titles.title")}>
          {hidden.map((item) => (
            <TitleRow key={item.id} item={item}>
              <Button size="sm" variant="ghost" loading={busy(item)} onClick={() => change(item, false)}>
                {t("item:spoilers.show")}
              </Button>
            </TitleRow>
          ))}
        </ul>
      ) : (
        <p className="text-sm text-muted">{t("spoilers.titles.empty")}</p>
      )}
    </div>
  );
}

function TitleRow({ item, children }: { item: ItemSummary; children: ReactNode }) {
  return (
    <li className="flex items-center gap-3 py-2">
      <Artwork
        candidates={posterCandidates(item)}
        width={40}
        alt=""
        title={item.title}
        mark={markGlyph(item.kind)}
        className="aspect-[2/3] w-10 shrink-0 overflow-hidden rounded"
      />
      <div className="min-w-0 flex-1">
        <Link to={itemUrl(item.id)} className="block truncate text-sm font-medium hover:text-accent">
          {item.title}
        </Link>
        {item.year ? <div className="text-xs text-muted">{item.year}</div> : null}
      </div>
      {children}
    </li>
  );
}
