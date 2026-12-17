import { Button, Hint, Spinner, Toaster, Wordmark, useAppearance } from "@uwusuite/design";
import { useCallback, useEffect, useState, type ReactNode } from "react";
import * as api from "./api";
import { Auth, KeyChanged } from "./auth/Auth";
import { message, toasts } from "./ui";
import { Workspace } from "./Workspace";

type Phase = "connecting" | "auth" | "docs" | { error: string } | { changed: string; pinned: string };

export function App() {
  useAppearance({ theme: "system" });
  const [phase, setPhase] = useState<Phase>("connecting");

  const connect = useCallback(() => {
    api
      .connect()
      .then((c) =>
        setPhase(c.state === "changed" ? { changed: c.key, pinned: c.pinned } : api.loggedIn() ? "docs" : "auth"),
      )
      .catch((e: unknown) => setPhase({ error: message(e) }));
  }, []);
  useEffect(connect, [connect]);

  let body: ReactNode;
  if (phase === "docs") body = <Workspace onLogout={() => setPhase("auth")} />;
  else if (phase === "connecting") body = <Spinner />;
  else if (phase === "auth") body = <Auth onDone={() => setPhase("docs")} />;
  else if ("error" in phase)
    body = (
      <section className="mx-auto flex w-full max-w-md flex-col gap-4 pt-12">
        <Wordmark product="Docs" className="text-2xl" />
        <Hint tone="danger">{phase.error}</Hint>
        <Button
          variant="primary"
          onClick={() => {
            setPhase("connecting");
            connect();
          }}
        >
          Erneut versuchen
        </Button>
      </section>
    );
  else
    body = (
      <KeyChanged
        current={phase.changed}
        onAccept={() => {
          api.acceptKey(phase.changed);
          setPhase("auth");
        }}
      />
    );
  return (
    <>
      {phase === "docs" ? body : <main className="flex min-h-dvh w-full flex-col gap-6 px-[max(1rem,env(safe-area-inset-left,0px))] py-5 sm:px-[max(1.5rem,env(safe-area-inset-left,0px))]">{body}</main>}
      <Toaster store={toasts} />
    </>
  );
}
