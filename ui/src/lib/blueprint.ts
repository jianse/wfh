import { useGameLangStore } from '@/stores/gameLang'

/**
 * 蓝图名的模板键。
 *
 * 三种客户端对同一条模板的翻译不同：WeGame 中文是 `|ITEM| 设计图`、国际服中文是
 * `|ITEM| 蓝图`、英文是 `|ITEM| Blueprint`，所以要按当前语言取模板再插值。
 */
export const BLUEPRINT_TEMPLATE_KEY = '/Lotus/Language/Items/BlueprintAndItem'

/**
 * 把产物名拼成蓝图名：取当前语言的模板，把 `|ITEM|` 换成产物名。
 *
 * 模板来自当前游戏语言表，所以三种语言下拼出来的后缀都正确。取不到模板时原样返回
 * 产物名；产物名里已经带这个后缀时（数据还没重新导出的那一版是拼好中文后缀的）也
 * 不再拼一遍，免得出现「…设计图 设计图」。
 */
export function blueprintName(product: string): string {
  const { table } = useGameLangStore()
  const template = table[BLUEPRINT_TEMPLATE_KEY]
  if (!template) return product

  const suffix = template.split('|ITEM|')[1] ?? ''
  if (suffix && product.endsWith(suffix)) return product

  return template.replace('|ITEM|', product)
}
