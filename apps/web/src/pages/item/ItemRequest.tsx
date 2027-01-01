import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { hasRequests, mayRequest, useItemRequest, useRequestSummary } from "@/api/requests";
import type { ItemDetail } from "@/api/types";
import { titleUrl } from "@/lib/urls";
import { StagePill } from "../requests/shared";

/**
 * How requests stand for a movie or show in a library. Asked for once the
 * page is on screen (its query starts after the page's first commit), and
 * only by accounts with requests to see.
 */
function useRequestState(item: ItemDetail) {
  const summary = useRequestSummary().data;
  const titled = item.kind === "movie" || item.kind === "show";
  return { summary, state: useItemRequest(item.id, titled && hasRequests(summary)).data };
}

/** Discover's page of a show with its season picker open, while this account can ask for seasons it lacks; else null. */
export function useMoreSeasonsUrl(item: ItemDetail): string | null {
  const { summary, state } = useRequestState(item);
  const more = state?.kind === "show" && !!state.askable?.length && mayRequest(summary);
  return more ? `${titleUrl("show", state.tmdb_id)}?pick=1` : null;
}

/** The stage of the request this account made or follows for a movie or show (anyone's, for managers); nothing shows without one. */
export function ItemRequestLine({ item }: { item: ItemDetail }) {
  const { t } = useTranslation("item");
  const { summary, state } = useRequestState(item);
  const request = state?.request;
  if (!request || !summary) return null;
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
      <StagePill request={request} manage={summary.manage} className="max-w-sm" />
      <Link to={titleUrl(request.kind, request.tmdb_id)} className="text-xs font-medium text-muted transition-colors hover:text-accent">
        {t("request.see")}
      </Link>
    </div>
  );
}
