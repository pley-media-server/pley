import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { ListMusic, Plus } from "lucide-react";
import { usePlaylists } from "@/api/lists";
import { Button } from "@/components/ui";
import { useDocumentTitle } from "@/lib/hooks";
import { PlaylistFormModal } from "./PlaylistFormModal";
import { PlaylistGrid } from "./PlaylistGrid";
import { playlistUrl } from "@/lib/urls";

export function PlaylistsPage() {
  const { t } = useTranslation(["item", "common"]);
  useDocumentTitle(t("playlists.title"));
  const navigate = useNavigate();
  const playlists = usePlaylists();
  const [creating, setCreating] = useState(false);
  const list = playlists.data ?? [];

  return (
    <div className="px-4 pb-12 pt-6 sm:px-8">
      <div className="mb-6 flex flex-wrap items-center justify-between gap-4">
        <div className="flex min-w-0 items-center gap-3">
          <div className="flex size-10 shrink-0 items-center justify-center rounded-lg bg-surface-2 text-accent">
            <ListMusic className="size-5" />
          </div>
          <h1 className="truncate text-2xl font-bold tracking-tight">{t("playlists.title")}</h1>
        </div>
        {list.length > 0 ? (
          <Button icon={<Plus className="size-4" />} onClick={() => setCreating(true)}>
            {t("playlistForm.new")}
          </Button>
        ) : null}
      </div>

      <PlaylistGrid query={playlists} list={list} emptyHint={t("playlists.emptyHint")} onCreate={() => setCreating(true)} />

      <PlaylistFormModal
        key={creating ? "open" : "closed"}
        open={creating}
        onClose={() => setCreating(false)}
        onCreated={(p) => void navigate(playlistUrl(p.id))}
      />
    </div>
  );
}
