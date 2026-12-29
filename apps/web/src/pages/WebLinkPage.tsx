import { Navigate, useLocation } from "react-router";
import { pageOfWebLink } from "@/lib/webLinks";

/**
 * Where links into Plex's and Jellyfin's web apps arrive (`/web/index.html#…`):
 * on to the title they name, or Home. Before the sign-in, whose way back
 * leaves out what is after the `#`.
 */
export function WebLinkPage() {
  const { hash } = useLocation();
  return <Navigate to={pageOfWebLink(hash) ?? "/"} replace />;
}
