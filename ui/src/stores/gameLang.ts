import { defineStore } from 'pinia'
import { ref, shallowRef } from 'vue'
import type { I18n } from 'vue-i18n'
import { list_game_langs, type GameLangInfo } from '@/api/gameLangs'
import { LOCALE_BASE, applyLocaleMessages } from '@/i18n'

/** localStorage key holding the selected game language id. */
const KEY = 'wfh-game-lang'

/**
 * The game languages the picker offers.
 *
 * These are also the fallback when the backend list cannot be reached, so the
 * picker still renders something sensible offline.
 */
export const DEFAULT_GAME_LANGS: GameLangInfo[] = [
  { id: 'cn_zh', label: 'WeGame 中文', available: true, entries: 0, file: 'lang.cn_zh.json' },
  { id: 'intl_zh', label: '国际服中文', available: false, entries: 0, file: 'lang.intl_zh.json' },
  { id: 'intl_en', label: '国际服英文', available: false, entries: 0, file: 'lang.intl_en.json' },
]

/** The game language used when nothing else is selected. */
export const DEFAULT_GAME_LANG = DEFAULT_GAME_LANGS[0].id

/** A game language table: internal language key -> text. */
export type LangTable = Record<string, string>

function readInitial(): string {
  try {
    const saved = localStorage.getItem(KEY)
    if (saved && DEFAULT_GAME_LANGS.some((o) => o.id === saved)) return saved
  } catch {
    /* localStorage 不可用时使用默认值 */
  }
  return DEFAULT_GAME_LANG
}

function persist(id: string) {
  try {
    localStorage.setItem(KEY, id)
  } catch {
    /* 忽略写入失败 */
  }
}

/**
 * Game data language (WeGame 中文 / 国际服中文 / 国际服英文).
 *
 * The published export data is language independent: its text values are the
 * game's internal language keys (`/Lotus/Language/...`). This store owns the
 * table that turns those keys into text (`key -> text`), and the data layer
 * (`util/localDB.ts`) applies it, so a language switch recomputes every dataset
 * a view reads.
 */
export const useGameLangStore = defineStore('gameLang', () => {
  const current = ref(readInitial())
  /** selectable languages, refreshed from the backend when reachable */
  const options = ref<GameLangInfo[]>(DEFAULT_GAME_LANGS)
  /** the table of the selected language: internal language key -> text */
  const table = shallowRef<LangTable>({})
  const loading = ref(false)
  const error = ref('')

  /** The option describing the currently selected language. */
  function optionFor(id: string): GameLangInfo {
    return options.value.find((o) => o.id === id) ?? DEFAULT_GAME_LANGS[0]
  }

  /** Refresh the selectable list (and each table's availability). */
  async function loadOptions() {
    try {
      const list = await list_game_langs()
      if (list.length) options.value = list
    } catch (err) {
      // non-fatal: the static defaults keep the picker usable
      console.warn('failed to list game languages:', err)
    }
  }

  /**
   * Switch to `id`: download its table, persist the choice and install it.
   *
   * The table is also handed to vue-i18n so any remaining `t()` call on a
   * language key still resolves. The UI locale itself never changes — only the
   * text behind the game's language keys.
   */
  async function select(id: string, i18n?: I18n) {
    const option = optionFor(id)
    loading.value = true
    error.value = ''
    try {
      const resp = await fetch(`${LOCALE_BASE}/${option.file}`, { cache: 'no-cache' })
      if (!resp.ok) throw new Error(`加载 ${option.label} 语言表失败：HTTP ${resp.status}`)

      const raw = (await resp.json()) as LangTable
      table.value = raw
      current.value = option.id
      persist(option.id)
      if (i18n) applyLocaleMessages(i18n, raw)
    } catch (err) {
      error.value = err instanceof Error ? err.message : String(err)
      throw err
    } finally {
      loading.value = false
    }
  }

  return {
    current,
    options,
    table,
    loading,
    error,
    optionFor,
    loadOptions,
    select,
  }
})
