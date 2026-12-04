import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import type { FacePerson } from "@/api/faces";
import { PersonPhoto } from "@/components/PersonCard";
import { personUrl } from "@/lib/urls";

const PHOTO = 44;

/**
 * "In this scene": the cast members on screen around the paused moment
 * (see `inThisScene`), each a link to their page. `onHover` keeps the
 * controls up while the pointer is over it.
 */
export function InThisScene({ people, onHover }: { people: FacePerson[]; onHover: (hovering: boolean) => void }) {
  const { t } = useTranslation("player");
  if (!people.length) return null;
  return (
    <section
      aria-label={t("scene.title")}
      className="absolute bottom-32 left-4 z-20 w-[min(calc(100vw-2rem),19rem)] animate-pop-in rounded-xl border border-white/10 bg-black/80 p-2 text-white shadow-2xl sm:left-8"
      onMouseEnter={() => onHover(true)}
      onMouseLeave={() => onHover(false)}
    >
      <h2 className="px-2 pb-1 pt-0.5 text-xs font-semibold text-white/70">{t("scene.title")}</h2>
      <ul className="max-h-[calc(100dvh-16rem)] overflow-y-auto">
        {people.map((person) => (
          <li key={person.id}>
            <Link
              to={personUrl(person.id)}
              className="group flex items-center gap-3 rounded-lg px-2 py-1.5 outline-none transition hover:bg-white/10 focus-visible:bg-white/10 focus-visible:ring-2 focus-visible:ring-accent"
            >
              <PersonPhoto name={person.name} url={person.photo_url} size={PHOTO} eager className="w-11 shrink-0" />
              <div className="min-w-0">
                <div className="truncate text-sm font-medium group-hover:text-accent" title={person.name}>
                  {person.name}
                </div>
                {person.character ? (
                  <div className="truncate text-xs text-white/60" title={person.character}>
                    {person.character}
                  </div>
                ) : null}
              </div>
            </Link>
          </li>
        ))}
      </ul>
    </section>
  );
}
