import { i18n } from '@/i18n'
import { useGameLangStore } from '@/stores/gameLang'
import { useUiStore } from '@/stores/ui'

/**
 * Switch the game data language and report the outcome.
 *
 * Shared by the topbar picker and the drawer picker, so both tell the user the
 * same thing. Returns whether the language actually changed.
 */
export async function switchGameLang(id: string): Promise<boolean> {
  const gameLang = useGameLangStore()
  const ui = useUiStore()

  try {
    await gameLang.select(id, i18n)
    ui.toast(
      'ok',
      '游戏语言已切换',
      `战甲、武器、Mod、遗物等名称现在显示为「${gameLang.optionFor(id).label}」。`,
    )
    return true
  } catch (err) {
    ui.toast('err', '游戏语言切换失败', gameLang.error || String(err))
    return false
  }
}
