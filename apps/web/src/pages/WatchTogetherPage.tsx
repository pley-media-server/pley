import { useEffect, useEffectEvent, useState, type FormEvent } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { useTranslation } from "react-i18next";
import { useMutation } from "@tanstack/react-query";
import { joinRoom, roomCodeOf, showRoomCode } from "@/api/rooms";
import type { Room } from "@/api/types";
import { Splash } from "@/auth";
import { Button, buttonClass, Field, TextInput } from "@/components/ui";
import { useDocumentTitle } from "@/lib/hooks";
import { encodeId } from "@/lib/ids";
import { roomError } from "@/lib/roomError";
import { AuthLayout } from "./AuthLayout";

const CODE_LENGTH = 8;

const roomPlayUrl = (room: Room) => `/play/${encodeId(room.item_id)}?room=${room.code}`;

/**
 * `/watch-together/:code`, a Watch Together room's link: joins it and opens
 * the player there. `/watch-together`: the same with a code typed in, or a
 * link pasted.
 */
export function WatchTogetherPage() {
  const { t } = useTranslation(["pages", "common"]);
  useDocumentTitle(t("watchTogether.title"));
  const { code: linked } = useParams();
  const navigate = useNavigate();
  const [code, setCode] = useState(() => roomCodeOf(linked ?? ""));
  const join = useMutation({
    mutationFn: joinRoom,
    // The player joins again as it opens, as the member this made.
    onSuccess: (room) => void navigate(roomPlayUrl(room), { replace: true }),
  });
  const follow = useEffectEvent(() => {
    if (linked) join.mutate(roomCodeOf(linked));
  });
  useEffect(() => follow(), [linked]);

  if (linked && !join.isError) return <Splash />;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (code.length === CODE_LENGTH && !join.isPending) join.mutate(code);
  };
  return (
    <AuthLayout title={t("watchTogether.title")} subtitle={t("watchTogether.enterCode")}>
      <form onSubmit={submit} className="space-y-4">
        <Field label={t("watchTogether.code")} htmlFor="code">
          <TextInput
            id="code"
            autoFocus
            autoComplete="off"
            autoCapitalize="characters"
            spellCheck={false}
            placeholder="XXXX-XXXX"
            value={showRoomCode(code)}
            onChange={(e) => {
              setCode(roomCodeOf(e.target.value));
              if (join.isError) join.reset();
            }}
            // Large, to compare: "!" wins over TextInput's own text-sm.
            className="indent-[0.3em] text-center font-mono text-2xl! font-semibold tracking-[0.3em]"
          />
        </Field>
        {join.error ? (
          <p role="alert" className="rounded-md border border-danger/40 bg-danger/10 px-3 py-2 text-sm text-danger">
            {roomError(join.error)}
          </p>
        ) : null}
        <Button
          type="submit"
          variant="primary"
          size="lg"
          className="w-full"
          loading={join.isPending}
          disabled={code.length !== CODE_LENGTH}
        >
          {t("watchTogether.join")}
        </Button>
        <Link to="/" className={buttonClass("ghost", "lg", "w-full")}>
          {t("watchTogether.home")}
        </Link>
      </form>
    </AuthLayout>
  );
}
