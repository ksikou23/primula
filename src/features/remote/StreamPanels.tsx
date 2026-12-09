import { useLayoutEffect, useRef, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Delete, X, type LucideIcon } from "lucide-react";
import type { AutoDisplay } from "./deviceSettings";
import type { RemoteEditKey, RemoteInput, RemoteMenuBarItem } from "./remoteConnection";
import { useModalDialog } from "./useModalDialog";

const editKeys: { key: RemoteEditKey; Icon: LucideIcon | null }[] = [
  { key: "backspace", Icon: Delete },
  { key: "delete", Icon: null },
  { key: "left", Icon: ArrowLeft },
  { key: "up", Icon: ArrowUp },
  { key: "down", Icon: ArrowDown },
  { key: "right", Icon: ArrowRight },
];

function sendableText(text: string): string {
  return text.replace(/\p{Cc}/gu, "");
}

// Keeps the iOS software keyboard open while editing keys or Send are pressed.
const keepTextFocus = (event: { preventDefault: () => void }) => event.preventDefault();

/** Sends text and editing keys to the game. The text is kept by the caller, so it survives closing the panel. */
export function TextInputPanel({
  text,
  onTextChange,
  onSend,
  onClose,
}: {
  text: string;
  onTextChange: (text: string) => void;
  /** Returns whether the input was sent. */
  onSend: (input: RemoteInput) => boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const field = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => field.current?.focus(), []);

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const sendable = sendableText(text);
    if (!sendable || !onSend({ action: "text", text: sendable })) return;
    onTextChange("");
  }

  return (
    <form
      className="remote-text-panel"
      aria-label={t("remote.textInputTitle")}
      onSubmit={submit}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          onClose();
        }
      }}
    >
      <div className="remote-edit-keys" role="group" aria-label={t("remote.editKeys")}>
        {editKeys.map(({ key, Icon }) => (
          <button
            key={key}
            type="button"
            aria-label={t(`remote.editKeyNames.${key}`)}
            title={t(`remote.editKeyNames.${key}`)}
            onPointerDown={keepTextFocus}
            onMouseDown={keepTextFocus}
            onClick={() => onSend({ action: "key", key })}
          >
            {Icon ? <Icon aria-hidden="true" /> : <span aria-hidden="true">Del</span>}
          </button>
        ))}
      </div>
      <div className="remote-text-row">
        <input
          ref={field}
          type="text"
          value={text}
          maxLength={200}
          enterKeyHint="send"
          aria-label={t("remote.textInputTitle")}
          autoComplete="off"
          onChange={(event) => onTextChange(event.target.value)}
        />
        <button
          type="submit"
          className="remote-confirm-primary"
          disabled={!sendableText(text)}
          onPointerDown={keepTextFocus}
          onMouseDown={keepTextFocus}
        >
          {t("remote.sendText")}
        </button>
        <button
          type="button"
          className="remote-icon-button"
          aria-label={t("remote.closeTextInput")}
          title={t("remote.closeTextInput")}
          onClick={onClose}
        >
          <X aria-hidden="true" />
        </button>
      </div>
    </form>
  );
}

/** The game window's menu bar, whose menus open in the game. */
export function MenuBarPanel({
  items,
  onOpen,
  onClose,
}: {
  items: RemoteMenuBarItem[];
  onOpen: (index: number) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  return (
    <section
      className="remote-text-panel remote-volume-panel"
      aria-label={t("remote.menuBar.title")}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          onClose();
        }
      }}
    >
      <div className="remote-volume-header">
        <h2>{t("remote.menuBar.title")}</h2>
        <button
          type="button"
          className="remote-icon-button"
          aria-label={t("remote.menuBar.close")}
          title={t("remote.menuBar.close")}
          onClick={onClose}
        >
          <X aria-hidden="true" />
        </button>
      </div>
      <div className="remote-menu-bar-items">
        {items.map((item, index) => (
          <button key={index} type="button" disabled={!item.enabled} onClick={() => onOpen(index)}>
            {item.label || t("remote.menuBar.unnamed", { number: index + 1 })}
          </button>
        ))}
      </div>
    </section>
  );
}

export function StreamHints({
  inputReady,
  controlChannel,
  threeFingerDisplay,
  middleHoldDisplay,
  appleMobile,
}: {
  inputReady: boolean;
  controlChannel: boolean;
  threeFingerDisplay: AutoDisplay;
  middleHoldDisplay: AutoDisplay;
  appleMobile: boolean;
}) {
  const { t } = useTranslation();
  return (
    <details className="remote-stream-hints">
      <summary>{t("remote.controlsHelp")}</summary>
      {!inputReady && (
        <p className="remote-stream-hints-note">
          {t(controlChannel ? "remote.noControlHint" : "remote.inputUnavailable")}
        </p>
      )}
      <h3>{t("remote.controlsGuide.inputTitle")}</h3>
      <ul>
        <li>{t("remote.controlsGuide.tap")}</li>
        <li>{t("remote.controlsGuide.hold")}</li>
        <li>{t("remote.controlsGuide.swipe")}</li>
        <li>{t("remote.controlsGuide.twoFingers")}</li>
      </ul>
      <h3>{t("remote.controlsGuide.textTitle")}</h3>
      <ul>
        <li>{t("remote.controlsGuide.textUsage")}</li>
        <li>{t("remote.controlsGuide.textPurpose")}</li>
      </ul>
      <h3>{t("remote.controlsGuide.displayTitle")}</h3>
      <ul>
        {threeFingerDisplay !== "none" && <li>{t("remote.controlsGuide.displayEnter")}</li>}
        {middleHoldDisplay !== "none" && <li>{t("remote.controlsGuide.displayEnterMiddle")}</li>}
        <li>{t("remote.controlsGuide.displayExit")}</li>
        <li>{t("remote.controlsGuide.displayCaution")}</li>
        <li>{t("remote.threeFingerWindowsHint")}</li>
        {appleMobile && <li>{t("remote.controlsGuide.fullscreenUnsupported")}</li>}
      </ul>
    </details>
  );
}

/** Offers to play the audio the stream started without. */
export function AudioPromptDialog({
  onEnable,
  onContinueMuted,
}: {
  onEnable: () => void;
  onContinueMuted: () => void;
}) {
  const { t } = useTranslation();
  const dialog = useRef<HTMLDialogElement>(null);
  useModalDialog(dialog, true);
  return (
    <dialog
      ref={dialog}
      className="remote-confirm"
      aria-labelledby="remote-audio-prompt-title"
      aria-describedby="remote-audio-prompt-description"
      onCancel={(event) => {
        event.preventDefault();
        onContinueMuted();
      }}
    >
      <h2 id="remote-audio-prompt-title">{t("remote.audioPrompt")}</h2>
      <p id="remote-audio-prompt-description">{t("remote.audioPromptHint")}</p>
      <div className="controls">
        <button onClick={onContinueMuted}>{t("remote.continueMuted")}</button>
        <button data-autofocus className="remote-confirm-primary" onClick={onEnable}>
          {t("remote.enableAudio")}
        </button>
      </div>
    </dialog>
  );
}
