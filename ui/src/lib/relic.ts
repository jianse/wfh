import { computed, type ComputedRef, type Ref } from 'vue'
import RarityIconCommon from '@/assets/icons/RarityIconCommon.png'
import RarityIconUncommon from '@/assets/icons/RarityIconUncommon.png'
import RarityIconRare from '@/assets/icons/RarityIconRare.png'
import { useTransStore } from '@/stores/translations'
import {
  relicRefine,
  relicTierCode,
  type Relic,
  type RelicRefine,
  type RelicReward,
} from '@/util/localDB'

export type { RelicRefine }

export const RELIC_IMG_BASE = 'https://content.warframe.com/PublicExport'

export interface RewardRow extends RelicReward {
  name_t?: string
}

export interface RelicRow {
  uniqueName: string
  name: string
  img: string
  /** 纪元代号（`T1`…`T5`）；显示用的中文名请走 `relicTierLabel` */
  tier: string
  /** 精炼等级，用于按普通/优良/无暇/光辉筛选 */
  refine: RelicRefine
  rewards: RewardRow[]
}

/**
 * 遗物名称里用于区分精炼等级的后缀（普通遗物没有后缀）。
 */
export function relicSuffix(uniqueName: string): string {
  switch (relicRefine(uniqueName)) {
    case 'Silver':
      return '[优良]'
    case 'Gold':
      return '[无暇]'
    case 'Platinum':
      return '[光辉]'
    default:
      return ''
  }
}

export function rarityIcon(rarity: string): string {
  switch (rarity) {
    case 'COMMON':
      return RarityIconCommon
    case 'UNCOMMON':
      return RarityIconUncommon
    case 'RARE':
      return RarityIconRare
  }
  return ''
}

/** 遗物的纪元：代号与中文名。 */
export const RELIC_TIERS = [
  { code: 'T1', label: '古纪' },
  { code: 'T2', label: '前纪' },
  { code: 'T3', label: '中纪' },
  { code: 'T4', label: '后纪' },
  { code: 'T5', label: '安魂' },
] as const

/**
 * 纪元代号对应的中文名，**仅用于显示**。
 *
 * 数据和 CSS 钩子（卡片的 `data-tier`）里一律用 `T1`…`T5` 这样的代号，中文名只
 * 出现在界面上。
 */
export function relicTierLabel(code: string): string {
  return RELIC_TIERS.find((t) => t.code === code)?.label ?? ''
}

/** 取 uniqueName 的最后一段。 */
export function lastSegment(uniqueName: string): string {
  return uniqueName.split('/').pop() ?? uniqueName
}

/**
 * 归一化 Prime 部件 key。
 *
 * 遗物奖励里的部件以 `...Blueprint` 结尾，而配方的材料以 `...Component`（战甲）
 * 或无后缀（武器部件）出现，去掉这些后缀后即可跨来源匹配同一部件。
 */
export function partKey(uniqueName: string): string {
  return lastSegment(uniqueName).replace(/(Blueprint|Component)$/, '')
}

/** 将本地缓存中的遗物映射为视图可直接渲染的行。 */
export function useRelicRows(relics: Ref<Relic[]> | ComputedRef<Relic[]>): ComputedRef<RelicRow[]> {
  const { wf_t } = useTransStore()
  return computed(() =>
    relics.value.map(
      (r): RelicRow => ({
        uniqueName: r.uniqueName,
        name: (wf_t(r.uniqueName, 'name') || r.name) + ' ' + relicSuffix(r.uniqueName),
        img: RELIC_IMG_BASE + r.textureLocation,
        tier: relicTierCode(r.uniqueName),
        refine: relicRefine(r.uniqueName),
        rewards: (r.relicRewards || []).map(
          (reward): RewardRow => ({
            ...reward,
            name_t: wf_t(reward.uniqueName, 'name') || reward.name,
          }),
        ),
      }),
    ),
  )
}
