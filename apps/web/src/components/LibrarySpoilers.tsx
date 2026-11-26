import { useTranslation } from "react-i18next";
import { Check } from "lucide-react";
import { errorMessage } from "@/api/client";
import { useSettings, useUpdateLibrary } from "@/api/hooks";
import type { Library, LibraryKind, LibrarySpoilers } from "@/api/types";
import { useAuth } from "@/auth";
import { Menu, MenuItem } from "./Menu";
import { ShushIcon } from "./ShushIcon";
import { useToast } from "./Toast";
import { IconButton, Select } from "./ui";

/** What a movie or show library's titles can hide of themselves, in the order offered. */
export const SPOILER_CHOICES: LibrarySpoilers[] = ["default", "new", "always", "never"];

/** Only movies and episodes hide their spoilers. */
export const hidesSpoilers = (kind: LibraryKind) => kind === "movies" || kind === "shows";

/** The choice in a library's settings (Settings → Libraries). */
export function LibrarySpoilersSelect({
  id,
  value,
  onChange,
}: {
  id: string;
  value: LibrarySpoilers;
  onChange: (value: LibrarySpoilers) => void;
}) {
  const { t } = useTranslation("common");
  return (
    <Select id={id} value={value} onChange={(e) => onChange(e.target.value as LibrarySpoilers)} className="w-56">
      {SPOILER_CHOICES.map((c) => (
        <option key={c} value={c}>
          {t(`librarySpoilers.choices.${c}`)}
        </option>
      ))}
    </Select>
  );
}

/**
 * Beside a library's name, for administrators while Settings → Spoilers is
 * on: the shh mark, lit while the library chose for itself, opening its
 * choice. Others see the mark on its shows' posters.
 */
export function LibrarySpoilersMenu({ library }: { library: Library }) {
  const { t } = useTranslation("common");
  const user = useAuth();
  const settings = useSettings(user.is_admin && hidesSpoilers(library.kind));
  const update = useUpdateLibrary();
  const toast = useToast();
  const value = library.spoilers;
  // A server from before the choice, or a library with nothing to hide.
  if (value === undefined || !hidesSpoilers(library.kind)) return null;
  if (!user.is_admin || settings.data?.spoilers !== true) return null;

  const choose = (spoilers: LibrarySpoilers) =>
    update.mutate(
      { id: library.id, spoilers },
      {
        onSuccess: () => toast.success(t("states.saved")),
        onError: (e) => toast.error(errorMessage(e)),
      },
    );
  const label = t("librarySpoilers.menu", { choice: t(`librarySpoilers.choices.${value}`) });
  return (
    <Menu
      align="left"
      label={t("librarySpoilers.label")}
      trigger={({ open, toggle }) => (
        <IconButton label={label} aria-haspopup="menu" aria-expanded={open} active={open || value !== "default"} onClick={toggle}>
          <ShushIcon className="size-4" />
        </IconButton>
      )}
    >
      {(close) =>
        SPOILER_CHOICES.map((c) => (
          <MenuItem key={c} icon={c === value ? <Check /> : <span className="block size-4" />} disabled={update.isPending} onClick={() => (close(), choose(c))}>
            {t(`librarySpoilers.choices.${c}`)}
          </MenuItem>
        ))
      }
    </Menu>
  );
}
