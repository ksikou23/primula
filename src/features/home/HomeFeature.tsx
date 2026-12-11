import { useTranslation } from "react-i18next";
import { WindowFeature } from "../window/WindowFeature";
import { GameFileFeature } from "../games/GameFileRegistration";
import { ProvisionalGames } from "./ProvisionalGames";
import { RunningGames } from "./RunningGames";
import type { InitialGameDetails } from "../games/GameDetailFeature";

export function HomeFeature({
  onOpenGame,
}: {
  onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => void;
}) {
  const { t } = useTranslation();

  return (
    <section className="mx-auto w-full max-w-3xl space-y-6">
      <h1 className="text-2xl font-semibold tracking-tight">{t("home.title")}</h1>
      <RunningGames onOpenGame={onOpenGame} />
      <ProvisionalGames />
      <WindowFeature />
      <GameFileFeature />
    </section>
  );
}
