import { FontsManageCard } from '@/components/settings/FontsManageCard';
import { PipelineDefaultsCard } from '@/components/settings/PipelineDefaultsCard';
import { TypesetDefaultsCard } from '@/components/settings/TypesetDefaultsCard';
import { WorkbenchPrefsCard } from '@/components/settings/WorkbenchPrefsCard';
import type { FontItem } from '@/lib/types';

interface GeneralSectionProps {
  settingsMap: Record<string, unknown>;
  fontsDir: string;
  fonts: FontItem[];
  onSetSetting: (key: string, value: unknown) => Promise<void>;
  onOpenFontsDir: () => void;
}

export function GeneralSection({
  settingsMap,
  fontsDir,
  fonts,
  onSetSetting,
  onOpenFontsDir,
}: GeneralSectionProps) {
  return (
    <div className="space-y-4">
      <PipelineDefaultsCard settingsMap={settingsMap} onSetSetting={onSetSetting} />
      <TypesetDefaultsCard settingsMap={settingsMap} fonts={fonts} onSetSetting={onSetSetting} />
      <WorkbenchPrefsCard settingsMap={settingsMap} onSetSetting={onSetSetting} />
      <FontsManageCard fontsDir={fontsDir} fonts={fonts} onOpenFontsDir={onOpenFontsDir} />
    </div>
  );
}
