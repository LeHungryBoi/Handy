import React from "react";
import { useTranslation } from "react-i18next";
import { Slider } from "../ui/Slider";
import { useSettings } from "../../hooks/useSettings";

interface ChunkTimingProps {
  descriptionMode?: "tooltip" | "inline";
  grouped?: boolean;
}

export const ChunkTiming: React.FC<ChunkTimingProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { settings, updateSetting, resetSetting, isUpdating } = useSettings();

  const formatSeconds = (value: number) => `${value.toFixed(1)}s`;

  return (
    <>
      <Slider
        value={settings?.live_chunk_pause_secs ?? 1.0}
        onChange={(value) => updateSetting("live_chunk_pause_secs", value)}
        onReset={() => resetSetting("live_chunk_pause_secs")}
        isResetting={isUpdating("live_chunk_pause_secs")}
        min={0.3}
        max={3}
        step={0.1}
        label={t("settings.advanced.chunkTiming.pause.title")}
        description={t("settings.advanced.chunkTiming.pause.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        formatValue={formatSeconds}
      />
      <Slider
        value={settings?.live_chunk_min_secs ?? 2.5}
        onChange={(value) => updateSetting("live_chunk_min_secs", value)}
        onReset={() => resetSetting("live_chunk_min_secs")}
        isResetting={isUpdating("live_chunk_min_secs")}
        min={1}
        max={5}
        step={0.5}
        label={t("settings.advanced.chunkTiming.min.title")}
        description={t("settings.advanced.chunkTiming.min.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        formatValue={formatSeconds}
      />
      <Slider
        value={settings?.live_chunk_target_secs ?? 12}
        onChange={(value) => updateSetting("live_chunk_target_secs", value)}
        onReset={() => resetSetting("live_chunk_target_secs")}
        isResetting={isUpdating("live_chunk_target_secs")}
        min={2}
        max={15}
        step={0.5}
        label={t("settings.advanced.chunkTiming.target.title")}
        description={t("settings.advanced.chunkTiming.target.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        formatValue={formatSeconds}
      />
      <Slider
        value={settings?.live_chunk_max_secs ?? 25}
        onChange={(value) => updateSetting("live_chunk_max_secs", value)}
        onReset={() => resetSetting("live_chunk_max_secs")}
        isResetting={isUpdating("live_chunk_max_secs")}
        min={4}
        max={25}
        step={0.5}
        label={t("settings.advanced.chunkTiming.max.title")}
        description={t("settings.advanced.chunkTiming.max.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        formatValue={formatSeconds}
      />
    </>
  );
};
