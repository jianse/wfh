import { nextTick } from 'vue'
import { createI18n, type I18n } from 'vue-i18n'

/**
 * Base URL of the published game language tables.
 *
 * They are static files of the site, under `locale/` (see
 * `publish_frontend_data`), so a deployment that serves them from elsewhere — a
 * CDN, an OSS bucket — points `VITE_LOCALE_BASEURL` at that `locale` directory.
 */
export const LOCALE_BASE: string = import.meta.env.VITE_LOCALE_BASEURL || '/locale'

export const SUPPORT_LOCALES = ['zh']

/**
 * The application's i18n instance.
 *
 * The UI locale is always `zh`; the *content* of its messages is swapped when
 * the user picks a different game language, see [`applyLocaleMessages`].
 */
export const i18n: I18n = createI18n({
  legacy: false,
  locale: 'zh',
})

export function setI18nLanguage(i18n: I18n, locale: string) {
  if (typeof i18n.global.locale === 'object' && 'value' in i18n.global.locale) {
    i18n.global.locale.value = locale
  } else {
    i18n.global.locale = locale
  }

  // i18n.global.locale.value = locale
  /**
   * NOTE:
   * If you need to specify the language setting for headers, such as the `fetch` API, set it here.
   * The following is an example for axios.
   *
   * axios.defaults.headers.common['Accept-Language'] = locale
   */
  document.querySelector('html')?.setAttribute('lang', locale)
}

/** The active UI locale, handling both the legacy and composition i18n modes. */
function uiLocale(i18n: I18n): string {
  const locale = i18n.global.locale
  return typeof locale === 'object' && 'value' in locale ? locale.value : (locale as string)
}

/**
 * Install an already loaded game language table as the messages of the current
 * UI locale.
 *
 * The game language is *not* the UI locale: the interface stays Chinese while
 * the game data (warframe / weapon / mod / relic names and descriptions)
 * switches between the WeGame Chinese, international Chinese and international
 * English tables. Each table is therefore installed over the same UI locale,
 * replacing the previous one.
 *
 * The table comes from `{LOCALE_BASE}/lang.{id}.json`, published by
 * `publish_frontend_data` from the game language table. It is passed in already
 * loaded so the game language store downloads it only once.
 */
export function applyLocaleMessages(i18n: I18n, messages: Record<string, string>) {
  i18n.global.setLocaleMessage(uiLocale(i18n), messages)
  return nextTick()
}
