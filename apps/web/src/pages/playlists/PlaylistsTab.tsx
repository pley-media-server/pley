import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { Plus } from "lucide-react";
import type { Id } from "@/api/types";
import { usePlaylists } from "@/api/lists";
import { Button } from "@/components/ui";
import { playlistUrl } from "@/lib/urls";
import { PlaylistFormModal } from "./PlaylistFormModal";
import { PlaylistGrid } from "./PlaylistGrid";

/**
 * A music library's Playlists tab: the profile's music playlists. One can
 * have songs of several libraries, so every music library shows them all
 * but the smart ones of another.
 */
export function PlaylistsTab({ libraryId }: { libraryId: Id }) {
  const { t } = useTranslation("item");
  const navigate = useNavigate();
  const playlists = usePlaylists();
  const [creating, setCreating] = useState(false);
  const list = (playlists.data ?? []).filter((p) => p.kind === "audio" && (p.library_id == null || p.library_id === libraryId));

  return (
    <div className="px-4 pt-4 sm:px-8">
      {list.length > 0 ? (
        <div className="mb-4 flex justify-end">
          <Button size="sm" icon={<Plus className="size-4" />} onClick={() => setCreating(true)}>
            {t("playlistForm.new")}
          </Button>
        </div>
      ) : null}
      <PlaylistGrid query={playlists} list={list} emptyHint={t("playlists.emptyMusicHint")} onCreate={() => setCreating(true)} />
      <PlaylistFormModal
        key={creating ? "open" : "closed"}
        open={creating}
        onClose={() => setCreating(false)}
        kind="audio"
        onCreated={(p) => void navigate(playlistUrl(p.id))}
      />
    </div>
  );
}
