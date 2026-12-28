import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";
import { Slider } from "../ui/Slider";
import { useSettings } from "../../hooks/useSettings";

interface ChunkTimingProps {
  descriptionMode?: "tooltip" | "inline";
  grouped?: boolean;
}

type ChunkPresetId = "accuracy" | "balanced" | "fast_context" | "fastest";

interface ChunkPresetValues {
  live_chunk_pause_secs: number;
  live_chunk_min_secs: number;
  live_chunk_target_secs: number;
  live_chunk_max_secs: number;
  live_chunk_overlap_prev_secs: number;
  live_chunk_overlap_next_secs: number;
}

interface ChunkPreset {
  id: ChunkPresetId;
  values: ChunkPresetValues;
}

// The measured strategies from the 195-recording live-chunking experiments:
// accuracy-first default, shorter chunks with context before each cut,
// shorter chunks with context on both sides, and the fastest cut-happy profile.
const CHUNK_PRESETS: ChunkPreset[] = [
  {
    id: "accuracy",
    values: {
      live_chunk_pause_secs: 1.0,
      live_chunk_min_secs: 2.5,
      live_chunk_target_secs: 12,
      live_chunk_max_secs: 25,
      live_chunk_overlap_prev_secs: 0,
      live_chunk_overlap_next_secs: 0,
    },
  },
  {
    id: "balanced",
    values: {
      live_chunk_pause_secs: 0.5,
      live_chunk_min_secs: 2.5,
      live_chunk_target_secs: 6,
      live_chunk_max_secs: 10,
      live_chunk_overlap_prev_secs: 1.0,
      live_chunk_overlap_next_secs: 0,
    },
  },
  {
    id: "fast_context",
    values: {
      live_chunk_pause_secs: 0.5,
      live_chunk_min_secs: 2.5,
      live_chunk_target_secs: 6,
      live_chunk_max_secs: 10,
      live_chunk_overlap_prev_secs: 1.0,
      live_chunk_overlap_next_secs: 1.0,
    },
  },
  {
    id: "fastest",
    values: {
      live_chunk_pause_secs: 0.3,
      live_chunk_min_secs: 1.5,
      live_chunk_target_secs: 4,
      live_chunk_max_secs: 7,
      live_chunk_overlap_prev_secs: 0,
      live_chunk_overlap_next_secs: 0,
    },
  },
];

const PRESET_KEYS: (keyof ChunkPresetValues)[] = [
  "live_chunk_pause_secs",
  "live_chunk_min_secs",
  "live_chunk_target_secs",
  "live_chunk_max_secs",
  "live_chunk_overlap_prev_secs",
  "live_chunk_overlap_next_secs",
];

export const ChunkTiming: React.FC<ChunkTimingProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { settings, updateSetting, resetSetting, isUpdating } = useSettings();

  const formatSeconds = (value: number) => `${value.toFixed(1)}s`;

  const currentValues: ChunkPresetValues = {
    live_chunk_pause_secs: settings?.live_chunk_pause_secs ?? 1.0,
    live_chunk_min_secs: settings?.live_chunk_min_secs ?? 2.5,
    live_chunk_target_secs: settings?.live_chunk_target_secs ?? 12,
    live_chunk_max_secs: settings?.live_chunk_max_secs ?? 25,
    live_chunk_overlap_prev_secs: settings?.live_chunk_overlap_prev_secs ?? 0,
    live_chunk_overlap_next_secs: settings?.live_chunk_overlap_next_secs ?? 0,
  };
  const matchedPreset = CHUNK_PRESETS.find((preset) =>
    PRESET_KEYS.every(
      (key) => Math.abs(preset.values[key] - currentValues[key]) < 1e-6,
    ),
  );
  const selectedPreset = matchedPreset?.id ?? "custom";
  const presetBusy = PRESET_KEYS.some((key) => isUpdating(key));

  const applyPreset = async (id: string) => {
    const preset = CHUNK_PRESETS.find((candidate) => candidate.id === id);
    if (!preset) return;
    for (const key of PRESET_KEYS) {
      if (Math.abs(preset.values[key] - currentValues[key]) > 1e-6) {
        await updateSetting(key, preset.values[key]);
      }
    }
  };

  const presetOptions = [
    ...CHUNK_PRESETS.map((preset) => ({
      value: preset.id,
      label: t(
        `settings.advanced.chunkTiming.preset.options.${preset.id}.label`,
      ),
      description: t(
        `settings.advanced.chunkTiming.preset.options.${preset.id}.description`,
      ),
    })),
    {
      value: "custom",
      label: t("settings.advanced.chunkTiming.preset.options.custom.label"),
      description: t(
        "settings.advanced.chunkTiming.preset.options.custom.description",
      ),
      disabled: true,
    },
  ];

  return (
    <>
      <SettingContainer
        title={t("settings.advanced.chunkTiming.preset.title")}
        description={t("settings.advanced.chunkTiming.preset.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <Dropdown
          options={presetOptions}
          selectedValue={selectedPreset}
          onSelect={(value) => void applyPreset(value)}
          disabled={presetBusy}
          className="w-[280px]"
        />
      </SettingContainer>
      <Slider
        value={currentValues.live_chunk_pause_secs}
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
        value={currentValues.live_chunk_min_secs}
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
        value={currentValues.live_chunk_target_secs}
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
        value={currentValues.live_chunk_max_secs}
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
      <Slider
        value={currentValues.live_chunk_overlap_prev_secs}
        onChange={(value) =>
          updateSetting("live_chunk_overlap_prev_secs", value)
        }
        onReset={() => resetSetting("live_chunk_overlap_prev_secs")}
        isResetting={isUpdating("live_chunk_overlap_prev_secs")}
        min={0}
        max={3}
        step={0.5}
        label={t("settings.advanced.chunkTiming.overlapPrev.title")}
        description={t("settings.advanced.chunkTiming.overlapPrev.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        formatValue={formatSeconds}
      />
      <Slider
        value={currentValues.live_chunk_overlap_next_secs}
        onChange={(value) =>
          updateSetting("live_chunk_overlap_next_secs", value)
        }
        onReset={() => resetSetting("live_chunk_overlap_next_secs")}
        isResetting={isUpdating("live_chunk_overlap_next_secs")}
        min={0}
        max={3}
        step={0.5}
        label={t("settings.advanced.chunkTiming.overlapNext.title")}
        description={t("settings.advanced.chunkTiming.overlapNext.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        formatValue={formatSeconds}
      />
    </>
  );
};
