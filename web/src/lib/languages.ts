// Metadata languages offered in pickers: common TMDB locales. Others can still be set via the API.
export const LANGUAGES = [
  'en-US', 'en-GB', 'sv-SE', 'nb-NO', 'da-DK', 'fi-FI', 'is-IS', 'de-DE', 'nl-NL', 'fr-FR', 'es-ES', 'es-MX',
  'it-IT', 'pt-PT', 'pt-BR', 'pl-PL', 'cs-CZ', 'hu-HU', 'ru-RU', 'uk-UA', 'tr-TR', 'el-GR', 'ar-SA', 'he-IL',
  'hi-IN', 'ja-JP', 'ko-KR', 'zh-CN', 'zh-TW', 'th-TH',
];

const english = new Intl.DisplayNames(['en'], { type: 'language' });

/** "Swedish (Sweden) · svenska (Sverige)": the English name, then the language's own. */
export function languageName(code: string): string {
  try {
    const en = english.of(code) ?? code;
    const own = new Intl.DisplayNames([code], { type: 'language' }).of(code);
    return own && own.toLowerCase() !== en.toLowerCase() ? `${en} · ${own}` : en;
  } catch {
    return code;
  }
}
