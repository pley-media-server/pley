import { X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Select } from "@/components/ui";
import { metadataLanguageChoices, metadataLanguageName } from "@/lib/metadataLanguages";

/** The languages whose movies and shows stay in them: those chosen, each with a button that removes it, and a list to add one from. */
export function OriginalLanguages({ id, value, onChange }: { id: string; value: string[]; onChange: (languages: string[]) => void }) {
  const { t } = useTranslation("settings");
  const choices = metadataLanguageChoices("en-US").filter((l) => !value.includes(l.value));
  return (
    <div className="space-y-2">
      {value.length > 0 ? (
        <ul className="flex flex-wrap gap-1.5">
          {value.map((language) => (
            <li key={language} className="inline-flex items-center gap-1 rounded bg-fg/10 py-0.5 pl-2 pr-0.5 text-xs font-semibold text-fg/90">
              {metadataLanguageName(language)}
              <button
                type="button"
                aria-label={t("metadata.originalLanguagesRemove", { language: metadataLanguageName(language) })}
                onClick={() => onChange(value.filter((l) => l !== language))}
                className="rounded p-0.5 text-subtle hover:bg-fg/10 hover:text-fg"
              >
                <X className="size-3" />
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      <Select id={id} value="" onChange={(e) => onChange([...value, e.target.value])} className="w-full">
        <option value="" disabled>
          {t("metadata.originalLanguagesAdd")}
        </option>
        {choices.map((l) => (
          <option key={l.value} value={l.value}>
            {l.label}
          </option>
        ))}
      </Select>
    </div>
  );
}
