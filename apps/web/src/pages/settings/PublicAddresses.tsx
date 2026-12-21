import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "lucide-react";
import { errorMessage } from "@/api/client";
import { useSaveSettings, useSettings } from "@/api/hooks";
import { canBePublic, signInKeys } from "@/api/signIn";
import { useToast } from "@/components/Toast";
import { Button, Card, IconButton, TextInput, touchTargetAround, touchTargetText } from "@/components/ui";
import { cn } from "@/lib/cn";

/**
 * The addresses people open Pley at (Settings → Network). Passkeys and the
 * sign-in provider work only at these: Pley can't tell its own address
 * from what a browser sends, so it is told. The page's own address is
 * offered when it isn't listed yet.
 */
export function PublicAddresses() {
  const { t } = useTranslation(["settings", "common"]);
  const settings = useSettings();
  const save = useSaveSettings();
  const qc = useQueryClient();
  const toast = useToast();
  const [draft, setDraft] = useState("");
  const addresses = settings.data?.public_addresses;
  // A server from before the setting.
  if (!addresses) return null;

  const here = window.location.origin;
  const saveAddresses = (next: string[], done?: () => void) =>
    save.mutate(
      { public_addresses: next },
      {
        onSuccess: () => {
          toast.success(t("common:states.saved"));
          // The provider's redirect URIs follow these.
          void qc.invalidateQueries({ queryKey: signInKeys.status });
          void qc.invalidateQueries({ queryKey: signInKeys.mine });
          done?.();
        },
        onError: (e) => toast.error(errorMessage(e)),
      },
    );
  const add = () => {
    const address = draft.trim();
    if (address) saveAddresses([...addresses, address], () => setDraft(""));
  };

  return (
    <Card className="space-y-3">
      <div>
        <h3 className="text-base font-semibold">{t("publicAddresses.title")}</h3>
        <p className="mt-0.5 text-sm text-muted">{t("publicAddresses.description")}</p>
      </div>
      {addresses.length ? (
        <ul className="space-y-1 text-sm">
          {addresses.map((address) => (
            <li key={address} className="flex items-center justify-between gap-2">
              <span className="truncate font-mono text-xs">{address}</span>
              <IconButton
                size="sm"
                className={touchTargetAround}
                label={t("publicAddresses.remove", { address })}
                disabled={save.isPending}
                onClick={() => saveAddresses(addresses.filter((a) => a !== address))}
              >
                <X className="size-4" />
              </IconButton>
            </li>
          ))}
        </ul>
      ) : null}
      <div className="flex gap-2">
        <TextInput
          aria-label={t("publicAddresses.address")}
          placeholder="https://media.example.com"
          spellCheck={false}
          autoCapitalize="off"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            // Its own: the network settings' form isn't saved by it.
            if (e.key === "Enter") {
              e.preventDefault();
              add();
            }
          }}
          className="min-w-0 flex-1 font-mono text-xs"
        />
        <Button icon={<Plus className="size-4" />} disabled={!draft.trim() || save.isPending} onClick={add}>
          {t("common:actions.add")}
        </Button>
      </div>
      {!addresses.includes(here) && canBePublic(here) ? (
        <button
          type="button"
          className={cn("text-xs font-medium text-accent hover:text-accent-hover disabled:opacity-50", touchTargetText)}
          disabled={save.isPending}
          onClick={() => saveAddresses([...addresses, here])}
        >
          {t("publicAddresses.addHere", { address: here })}
        </button>
      ) : null}
    </Card>
  );
}
