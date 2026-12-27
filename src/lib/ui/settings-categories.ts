/** Which Settings category to show. Pure module: runs under `node --test`. */
/** localStorage: the category the desktop Settings page shows. */
export const SETTINGS_CATEGORY_KEY = "adboard-settings-category";

export interface SettingsCategory {
  id: string;
  label: string;
  group: string;
}

/** The remembered category if it still exists (Account can disappear), else the first one. */
export function pickCategory(categories: readonly SettingsCategory[], stored: string | null | undefined): string {
  const found = categories.find((category) => category.id === stored);
  return (found ?? categories[0])?.id ?? "";
}
