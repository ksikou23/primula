import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft, Crosshair, Trash2 } from "lucide-react";
import {
  AUTO_DISPLAYS,
  BLACK_BAR_TARGETS,
  INFO_PLAYTIMES,
  DEFAULT_SETTINGS,
  DISPLAY_SETTINGS,
  isDefaultSettings,
  LANGUAGES,
  MAX_INFO_SIZE,
  MIN_INFO_SIZE,
  NORMAL_INFO_MODES,
  EXPANDED_INFO_MODES,
  STREAM_QUALITIES,
  THEMES,
  type RemoteSettings,
  type SettingsChange,
} from "./deviceSettings";
import type { StreamGame } from "./sessionApi";
import { infoFontSize, formatInfoPlaytime, InfoText } from "./StreamInfo";
import { useModalDialog } from "./useModalDialog";

const LANGUAGE_LABELS = {
  system: "settings.general.language.system",
  en: "settings.general.language.english",
  ja: "settings.general.language.japanese",
} as const;

function kebab(value: string): string {
  return value.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`);
}

/** The settings this browser keeps for the remote screen, with a confirmation before resetting them. */
export function RemoteSettingsPanel({
  open,
  onClose,
  settings,
  onChange,
  cancelInput,
  canFullscreen,
  canAutoEnableAudio,
  canMixAudio,
  unavailableFeatures,
  streamGame,
  canPickBlackBarPoint,
  onPickBlackBarPoint,
}: {
  open: boolean;
  onClose: () => void;
  settings: RemoteSettings;
  onChange: (change: SettingsChange) => void;
  /** Ends a press in progress, for changes to where input lands. */
  cancelInput: () => void;
  canFullscreen: boolean;
  /** Safari on iOS plays a stream's audio only after the user's action on the page. */
  canAutoEnableAudio: boolean;
  /** Safari 16.4 and later can play the stream's audio along with other apps' audio. */
  canMixAudio: boolean;
  unavailableFeatures: string[];
  streamGame: StreamGame | null;
  canPickBlackBarPoint: boolean;
  onPickBlackBarPoint: () => void;
}) {
  const { t } = useTranslation();
  const [resetSettingsOpen, setResetSettingsOpen] = useState(false);
  const resetSettingsDialog = useRef<HTMLDialogElement>(null);
  useModalDialog(resetSettingsDialog, resetSettingsOpen);
  const {
    blackBarClick,
    blackBarTarget,
    blackBarPoints,
    mouseHover,
    reverseWheel,
    reverseSwipe,
    fixedWheelScroll,
    hideUnavailableButtons,
  } = settings;
  // Without anything to show, where and how large does not matter.
  const hasInfo = settings.showClock || settings.infoPlaytime !== "none";
  const savedGamePoint = streamGame ? blackBarPoints[streamGame.gameId] : undefined;
  const savedBlackBarPoints = Object.entries(blackBarPoints).sort(([, a], [, b]) =>
    (a.title ?? "").localeCompare(b.title ?? ""),
  );

  function deleteBlackBarPoint(gameId: string) {
    cancelInput();
    onChange((current) => ({
      blackBarPoints: Object.fromEntries(Object.entries(current.blackBarPoints).filter(([id]) => id !== gameId)),
    }));
  }

  function resetSettings() {
    // Changing where clicks land must not leave a press that began under the old settings.
    cancelInput();
    onChange(DEFAULT_SETTINGS);
    setResetSettingsOpen(false);
  }

  return (
    <section className="remote-settings" hidden={!open} aria-labelledby="remote-settings-title">
      <div className="remote-settings-header">
        <button
          type="button"
          className="remote-icon-button"
          onClick={onClose}
          aria-label={t("remote.closeSettings")}
          title={t("remote.closeSettings")}
        >
          <ArrowLeft aria-hidden="true" />
        </button>
        <h2 id="remote-settings-title">{t("remote.settings")}</h2>
      </div>
      <p className="remote-settings-note">{t("remote.settingsDeviceOnly")}</p>
      <h3>{t("remote.inputSettings")}</h3>
      <label className="remote-switch">
        <input
          type="checkbox"
          role="switch"
          checked={blackBarClick}
          onChange={(event) => {
            cancelInput();
            onChange({ blackBarClick: event.target.checked });
          }}
        />
        <span>{t("remote.blackBarClick")}</span>
      </label>
      <div className="remote-black-bar-options">
        <p className="remote-settings-note">{t("remote.blackBarPointHelp")}</p>
        {streamGame && (
          <p>
            {savedGamePoint
              ? t("remote.blackBarPointCurrent", {
                  title: streamGame.title || t("remote.untitledGame"),
                  x: Math.round(savedGamePoint.x * 100),
                  y: Math.round(savedGamePoint.y * 100),
                })
              : t("remote.blackBarPointCurrentUnset", {
                  title: streamGame.title || t("remote.untitledGame"),
                })}
          </p>
        )}
        <button
          type="button"
          className="remote-black-bar-pick"
          disabled={!blackBarClick || !canPickBlackBarPoint}
          onClick={onPickBlackBarPoint}
        >
          <Crosshair aria-hidden="true" />
          {t("remote.pickBlackBarPoint")}
        </button>
        {!canPickBlackBarPoint && <p className="remote-settings-note">{t("remote.pickBlackBarPointUnavailable")}</p>}
        <h4 id="remote-black-bar-target-title">{t("remote.blackBarTarget")}</h4>
        <div className="remote-choice-group" role="radiogroup" aria-labelledby="remote-black-bar-target-title">
          {BLACK_BAR_TARGETS.map((target) => (
            <label key={target} className="remote-choice" aria-disabled={!blackBarClick || undefined}>
              <input
                type="radio"
                name="remote-black-bar-target"
                value={target}
                disabled={!blackBarClick}
                checked={blackBarTarget === target}
                onChange={() => {
                  cancelInput();
                  onChange({ blackBarTarget: target });
                }}
              />
              <span>{t(`remote.blackBarTargets.${target}`)}</span>
            </label>
          ))}
        </div>
        <h4 id="remote-black-bar-points-title">{t("remote.blackBarPoints")}</h4>
        {savedBlackBarPoints.length === 0 ? (
          <p className="remote-settings-note">{t("remote.blackBarPointsEmpty")}</p>
        ) : (
          <ul className="remote-black-bar-point-list" aria-labelledby="remote-black-bar-points-title">
            {savedBlackBarPoints.map(([gameId, point]) => {
              const title = point.title || t("remote.untitledGame");
              return (
                <li key={gameId}>
                  <span className="remote-black-bar-point-title">{title}</span>
                  <span>
                    {t("remote.blackBarPointValue", {
                      x: Math.round(point.x * 100),
                      y: Math.round(point.y * 100),
                    })}
                  </span>
                  <button
                    type="button"
                    className="remote-icon-button"
                    aria-label={t("remote.deleteBlackBarPoint", { title })}
                    title={t("remote.deleteBlackBarPoint", { title })}
                    onClick={() => deleteBlackBarPoint(gameId)}
                  >
                    <Trash2 aria-hidden="true" />
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>
      <label className="remote-switch">
        <input
          type="checkbox"
          role="switch"
          checked={mouseHover}
          onChange={(event) => onChange({ mouseHover: event.target.checked })}
        />
        <span>{t("remote.mouseHover")}</span>
      </label>
      <label className="remote-switch">
        <input
          type="checkbox"
          role="switch"
          checked={reverseWheel}
          onChange={(event) => onChange({ reverseWheel: event.target.checked })}
        />
        <span>{t("remote.reverseWheel")}</span>
      </label>
      <label className="remote-switch">
        <input
          type="checkbox"
          role="switch"
          checked={reverseSwipe}
          onChange={(event) => onChange({ reverseSwipe: event.target.checked })}
        />
        <span>{t("remote.reverseSwipe")}</span>
      </label>
      <label className="remote-switch">
        <input
          type="checkbox"
          role="switch"
          checked={fixedWheelScroll}
          aria-describedby="remote-fixed-wheel-scroll-note"
          onChange={(event) => onChange({ fixedWheelScroll: event.target.checked })}
        />
        <span>{t("remote.fixedWheelScroll")}</span>
      </label>
      <p id="remote-fixed-wheel-scroll-note" className="remote-settings-note">
        {t("remote.fixedWheelScrollHint")}
      </p>
      <label className="remote-switch">
        <input
          type="checkbox"
          role="switch"
          checked={hideUnavailableButtons}
          aria-describedby="remote-hide-unavailable-buttons-targets"
          onChange={(event) => onChange({ hideUnavailableButtons: event.target.checked })}
        />
        <span>{t("remote.hideUnavailableButtons")}</span>
      </label>
      <p id="remote-hide-unavailable-buttons-targets" className="remote-settings-note">
        {unavailableFeatures.length > 0
          ? t("remote.hideUnavailableButtonsTargets", {
              targets: unavailableFeatures
                .map((feature) => t(`remote.unavailableFeatures.${feature}`))
                .join(t("remote.listSeparator")),
            })
          : t("remote.hideUnavailableButtonsNoTargets")}
      </p>
      <hr className="remote-settings-divider" />
      <div className="remote-display-settings">
        {DISPLAY_SETTINGS.map((key) => (
          <div key={key}>
            <h3 id={`remote-${kebab(key)}-title`}>{t(`remote.${key}`)}</h3>
            <div className="remote-choice-group" role="radiogroup" aria-labelledby={`remote-${kebab(key)}-title`}>
              {AUTO_DISPLAYS.map((mode) => {
                const disabled = mode === "fullscreen" && !canFullscreen;
                return (
                  <label key={mode} className="remote-choice" aria-disabled={disabled || undefined}>
                    <input
                      type="radio"
                      name={`remote-${kebab(key)}`}
                      value={mode}
                      disabled={disabled}
                      checked={settings[key] === mode}
                      onChange={() => onChange({ [key]: mode })}
                    />
                    <span>{t(`remote.autoDisplayModes.${mode}`)}</span>
                  </label>
                );
              })}
            </div>
            {key === "threeFingerDisplay" && (
              <p className="remote-settings-note">{t("remote.threeFingerWindowsHint")}</p>
            )}
          </div>
        ))}
      </div>
      {!canFullscreen && <p className="remote-settings-note">{t("remote.fullscreenNotSupported")}</p>}
      <hr className="remote-settings-divider" />
      <div className="remote-info-settings">
        <h3>{t("remote.streamInfo")}</h3>
        <div className="remote-display-settings">
          <div>
            <h4 id="remote-show-clock-title">{t("remote.showClock")}</h4>
            <div className="remote-choice-group" role="radiogroup" aria-labelledby="remote-show-clock-title">
              {[false, true].map((shown) => (
                <label key={String(shown)} className="remote-choice">
                  <input
                    type="radio"
                    name="remote-show-clock"
                    value={shown ? "on" : "off"}
                    checked={settings.showClock === shown}
                    onChange={() => onChange({ showClock: shown })}
                  />
                  <span>{t(`remote.showClockModes.${shown ? "on" : "off"}`)}</span>
                </label>
              ))}
            </div>
          </div>
          <div>
            <h4 id="remote-info-playtime-title">{t("remote.infoPlaytime")}</h4>
            <div className="remote-choice-group" role="radiogroup" aria-labelledby="remote-info-playtime-title">
              {INFO_PLAYTIMES.map((mode) => (
                <label key={mode} className="remote-choice">
                  <input
                    type="radio"
                    name="remote-info-playtime"
                    value={mode}
                    checked={settings.infoPlaytime === mode}
                    onChange={() => onChange({ infoPlaytime: mode })}
                  />
                  <span>{t(`remote.infoPlaytimeModes.${mode}`)}</span>
                </label>
              ))}
            </div>
          </div>
        </div>
        <p className="remote-settings-note">{t("remote.infoPlaytimeHint")}</p>
        <div className="remote-display-settings">
          <div>
            <h4 id="remote-expanded-info-title">{t("remote.expandedInfo")}</h4>
            <div className="remote-choice-group" role="radiogroup" aria-labelledby="remote-expanded-info-title">
              {EXPANDED_INFO_MODES.map((mode) => (
                <label key={mode} className="remote-choice" aria-disabled={!hasInfo || undefined}>
                  <input
                    type="radio"
                    name="remote-expanded-info"
                    value={mode}
                    disabled={!hasInfo}
                    checked={settings.expandedInfo === mode}
                    onChange={() => onChange({ expandedInfo: mode })}
                  />
                  <span>{t(`remote.expandedInfoModes.${mode}`)}</span>
                </label>
              ))}
            </div>
          </div>
          <div>
            <h4 id="remote-normal-info-title">{t("remote.normalInfo")}</h4>
            <div className="remote-choice-group" role="radiogroup" aria-labelledby="remote-normal-info-title">
              {NORMAL_INFO_MODES.map((mode) => (
                <label key={mode} className="remote-choice" aria-disabled={!hasInfo || undefined}>
                  <input
                    type="radio"
                    name="remote-normal-info"
                    value={mode}
                    disabled={!hasInfo}
                    checked={settings.normalInfo === mode}
                    onChange={() => onChange({ normalInfo: mode })}
                  />
                  <span>{t(`remote.normalInfoModes.${mode}`)}</span>
                </label>
              ))}
            </div>
          </div>
        </div>
        <p className="remote-settings-note">{t("remote.infoHint")}</p>
        <div className="remote-info-size">
          <h4>{t("remote.infoSize")}</h4>
          <div className="remote-volume-row">
            <input
              type="range"
              min={MIN_INFO_SIZE}
              max={MAX_INFO_SIZE}
              step={10}
              value={settings.infoSize}
              disabled={!hasInfo}
              aria-label={t("remote.infoSize")}
              onChange={(event) => onChange({ infoSize: Number(event.currentTarget.value) })}
            />
            <output className="remote-volume-value">{`${settings.infoSize}%`}</output>
          </div>
          {/* The stream is out of view while the settings are open. */}
          <div className="remote-info-sample" aria-hidden="true">
            <div className="remote-info" style={{ fontSize: infoFontSize(settings.infoSize) }}>
              <InfoText
                time={settings.showClock ? "12:34" : null}
                playtime={
                  settings.infoPlaytime === "none"
                    ? null
                    : formatInfoPlaytime(settings.infoPlaytime === "total" ? 45_240 : 4_980)
                }
              />
            </div>
          </div>
          <p className="remote-settings-note">{t("remote.infoSizeHint")}</p>
        </div>
      </div>
      <hr className="remote-settings-divider" />
      <label className="remote-switch" aria-disabled={!canAutoEnableAudio || undefined}>
        <input
          type="checkbox"
          role="switch"
          disabled={!canAutoEnableAudio}
          checked={canAutoEnableAudio && settings.autoEnableAudio}
          aria-describedby="remote-auto-enable-audio-note"
          onChange={(event) => onChange({ autoEnableAudio: event.target.checked })}
        />
        <span>{t("remote.autoEnableAudio")}</span>
      </label>
      <p id="remote-auto-enable-audio-note" className="remote-settings-note">
        {t(canAutoEnableAudio ? "remote.autoEnableAudioHint" : "remote.autoEnableAudioNotSupported")}
      </p>
      <label className="remote-switch" aria-disabled={!canMixAudio || undefined}>
        <input
          type="checkbox"
          role="switch"
          disabled={!canMixAudio}
          checked={canMixAudio && settings.mixAudio}
          aria-describedby="remote-mix-audio-note"
          onChange={(event) => onChange({ mixAudio: event.target.checked })}
        />
        <span>{t("remote.mixAudio")}</span>
      </label>
      <p id="remote-mix-audio-note" className="remote-settings-note">
        {t(canMixAudio ? "remote.mixAudioHint" : "remote.mixAudioNotSupported")}
      </p>
      <hr className="remote-settings-divider" />
      <h3 id="remote-stream-quality-title">{t("remote.streamQuality")}</h3>
      <div className="remote-choice-group" role="radiogroup" aria-labelledby="remote-stream-quality-title">
        {STREAM_QUALITIES.map((quality) => (
          <label key={quality} className="remote-choice">
            <input
              type="radio"
              name="remote-stream-quality"
              value={quality}
              checked={settings.streamQuality === quality}
              onChange={() => onChange({ streamQuality: quality })}
            />
            <span>{t(`remote.streamQualities.${quality}`)}</span>
          </label>
        ))}
      </div>
      <p className="remote-settings-note">{t(`remote.streamQualityHints.${settings.streamQuality}`)}</p>
      <p className="remote-settings-note">{t("remote.streamQualityApplies")}</p>
      {streamGame?.quality && (
        <p className="remote-settings-note">
          {t("remote.streamQualityCurrent", { quality: t(`remote.streamQualities.${streamGame.quality}`) })}
        </p>
      )}
      <hr className="remote-settings-divider" />
      <h3 id="remote-language-title">{t("settings.general.language.title")}</h3>
      <div className="remote-choice-group" role="radiogroup" aria-labelledby="remote-language-title">
        {LANGUAGES.map((language) => (
          <label key={language} className="remote-choice">
            <input
              type="radio"
              name="remote-language"
              value={language}
              checked={settings.language === language}
              onChange={() => onChange({ language })}
            />
            <span>{t(LANGUAGE_LABELS[language])}</span>
          </label>
        ))}
      </div>
      <p className="remote-settings-note">{t("remote.languageHint")}</p>
      <hr className="remote-settings-divider" />
      <h3 id="remote-theme-title">{t("remote.theme")}</h3>
      <div className="remote-choice-group" role="radiogroup" aria-labelledby="remote-theme-title">
        {THEMES.map((theme) => (
          <label key={theme} className="remote-choice">
            <input
              type="radio"
              name="remote-theme"
              value={theme}
              checked={settings.theme === theme}
              onChange={() => onChange({ theme })}
            />
            <span>{t(`remote.themes.${theme}`)}</span>
          </label>
        ))}
      </div>
      <p className="remote-settings-note">{t("remote.themeHint")}</p>
      <button
        type="button"
        className="remote-settings-reset"
        disabled={isDefaultSettings(settings)}
        onClick={() => setResetSettingsOpen(true)}
      >
        {t("remote.resetSettings")}
      </button>
      {resetSettingsOpen && (
        <dialog
          ref={resetSettingsDialog}
          className="remote-confirm"
          aria-labelledby="remote-reset-settings-title"
          aria-describedby="remote-reset-settings-description"
          onCancel={(event) => {
            event.preventDefault();
            setResetSettingsOpen(false);
          }}
        >
          <h2 id="remote-reset-settings-title">{t("remote.resetSettingsConfirmation")}</h2>
          <p id="remote-reset-settings-description">{t("remote.resetSettingsHint")}</p>
          <div className="controls">
            <button data-autofocus onClick={() => setResetSettingsOpen(false)}>
              {t("remote.cancelResetSettings")}
            </button>
            <button className="remote-confirm-danger" onClick={resetSettings}>
              {t("remote.resetSettingsAction")}
            </button>
          </div>
        </dialog>
      )}
    </section>
  );
}
