import { useState } from "react";
import reactLogo from "../../assets/react.svg";
import { Toast } from "@base-ui/react/toast";
import { invoke } from "@tauri-apps/api/core";
import { X } from "lucide-react";
import { useTranslation } from "react-i18next";
import "./GreetingFeature.css";

type GreetingResult = {
  name: string;
  characterCount: number;
};

export function GreetingFeature() {
  return (
    <Toast.Provider>
      <GreetingFeatureContent />
      <GreetingToastViewport />
    </Toast.Provider>
  );
}

function GreetingFeatureContent() {
  const { t } = useTranslation();
  const { add } = Toast.useToastManager();
  const [greetingResult, setGreetingResult] = useState<GreetingResult | null>(
    null
  );
  const [name, setName] = useState("");

  function showErrorToast(description: string) {
    add({
      title: t("greeting.errorTitle"),
      description,
      type: "error",
      priority: "high",
    });
  }

  async function greet() {
    setGreetingResult(null);

    if (!name.trim()) {
      showErrorToast(t("greeting.errorEmptyName"));
      return;
    }

    try {
      setGreetingResult(await invoke<GreetingResult>("greet", { name }));
    } catch (error) {
      const isInvalidName = error === "name_is_error";
      if (!isInvalidName) {
        console.error("Failed to invoke greet command:", error);
      }

      showErrorToast(
        isInvalidName ? t("greeting.errorName") : t("greeting.errorGeneric")
      );
    }
  }

  return (
    <section className="container greeting-feature">
      <h1>{t("greeting.title")}</h1>

      <div className="row">
        <a href="https://vite.dev" target="_blank">
          <img
            src="/vite.svg"
            className="logo vite"
            alt={t("greeting.viteLogoAlt")}
          />
        </a>
        <a href="https://tauri.app" target="_blank">
          <img
            src="/tauri.svg"
            className="logo tauri"
            alt={t("greeting.tauriLogoAlt")}
          />
        </a>
        <a href="https://react.dev" target="_blank">
          <img
            src={reactLogo}
            className="logo react"
            alt={t("greeting.reactLogoAlt")}
          />
        </a>
      </div>
      <p>{t("greeting.description")}</p>

      <form
        className="row"
        onSubmit={(event) => {
          event.preventDefault();
          greet();
        }}
      >
        <input
          id="greet-input"
          onChange={(event) => setName(event.currentTarget.value)}
          placeholder={t("greeting.namePlaceholder")}
        />
        <button type="submit">{t("greeting.submit")}</button>
      </form>
      {greetingResult !== null && (
        <p>
          {t("greeting.message", {
            name: greetingResult.name,
            characterCount: greetingResult.characterCount,
          })}
        </p>
      )}
      <div className="error-hints">
        <p className="text-sm text-muted-foreground">
          {t("greeting.errorHint")}
        </p>
        <p className="text-sm text-muted-foreground">
          {t("greeting.emptyNameHint")}
        </p>
      </div>
    </section>
  );
}

function GreetingToastViewport() {
  const { t } = useTranslation();
  const { toasts } = Toast.useToastManager();

  return (
    <Toast.Portal>
      <Toast.Viewport className="fixed right-4 bottom-4 z-50 flex w-96 max-w-[calc(100vw_-_2rem)] flex-col gap-2 outline-none">
        {toasts.map((toast) => (
          <Toast.Root
            key={toast.id}
            toast={toast}
            className="flex items-start gap-3 rounded-lg border border-destructive/40 bg-card p-4 text-card-foreground shadow-lg outline-none transition-all duration-200 data-[starting-style]:translate-y-2 data-[starting-style]:opacity-0 data-[ending-style]:translate-y-2 data-[ending-style]:opacity-0"
          >
            <Toast.Content className="min-w-0 flex-1">
              <Toast.Title className="font-semibold">{toast.title}</Toast.Title>
              <Toast.Description className="text-sm text-muted-foreground">
                {toast.description}
              </Toast.Description>
            </Toast.Content>
            <Toast.Close
              aria-label={t("common.close")}
              className="rounded-sm p-1 text-muted-foreground hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
            >
              <X aria-hidden="true" className="size-4" />
            </Toast.Close>
          </Toast.Root>
        ))}
      </Toast.Viewport>
    </Toast.Portal>
  );
}
