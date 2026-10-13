<script setup lang="ts">
import { computed, ref } from 'vue'
import { isDefaultRelicRefine, useORelics } from '@/util/localDB'
import { useCatalogStore } from '@/stores/catalog'
import { useRelicRows, type RelicRefine, type RelicRow } from '@/lib/relic'
import RelicCard from '@/components/RelicCard.vue'

const catalog = useCatalogStore()
const relics = useORelics()

const tier = ref('Any')
const TABS = [
  { cat: 'Any', label: '全部' },
  { cat: 'T1', label: '古纪' },
  { cat: 'T2', label: '前纪' },
  { cat: 'T3', label: '中纪' },
  { cat: 'T4', label: '后纪' },
  { cat: 'T5', label: '安魂' },
]

/**
 * 精炼等级筛选。
 *
 * 同一件遗物有普通/优良/无暇/光辉四个条目，默认只看普通遗物，否则列表里每件
 * 遗物都会重复四遍。
 */
type RefineFilter = RelicRefine | 'Any'
const refine = ref<RefineFilter>('Bronze')
const REFINE_OPTIONS: { value: RefineFilter; label: string }[] = [
  { value: 'Bronze', label: '普通' },
  { value: 'Silver', label: '优良' },
  { value: 'Gold', label: '无暇' },
  { value: 'Platinum', label: '光辉' },
  { value: 'Any', label: '全部精炼' },
]

/** 普通遗物那一档同时包含没有精炼后缀的特殊遗物。 */
function matchesRefine(r: RelicRow, want: RefineFilter): boolean {
  if (want === 'Any') return true
  if (want === 'Bronze') return isDefaultRelicRefine(r.refine)
  return r.refine === want
}

const mapped = useRelicRows(relics)

/** 选定精炼等级下的全部遗物（纪元与关键字在它之上再筛）。 */
const byRefine = computed(() => mapped.value.filter((r) => matchesRefine(r, refine.value)))

const list = computed(() => {
  const q = catalog.relicQuery.trim().toLowerCase()
  return byRefine.value.filter((r) => {
    if (tier.value !== 'Any' && r.tier !== tier.value) return false
    if (q && !(r.name + r.rewards.map((x) => x.name_t).join(' ')).toLowerCase().includes(q))
      return false
    return true
  })
})

const totalCount = computed(() => byRefine.value.length)
</script>

<template>
  <section class="view active" id="view-relics" data-od-id="relics">
    <div class="page-head">
      <p class="eyebrow">数据库 · 遗物</p>
      <h1 class="h2">遗物</h1>
      <p class="lead">通过虚空裂缝开启，获得 Prime 部件，来自本地缓存数据。</p>
    </div>

    <div class="tabs" id="relics-tabs" role="tablist" aria-label="遗物纪元">
      <button
        v-for="t in TABS"
        :key="t.cat"
        class="tab"
        :class="{ active: tier === t.cat }"
        role="tab"
        :aria-selected="tier === t.cat ? 'true' : 'false'"
        @click="tier = t.cat"
      >
        {{ t.label }}
      </button>
    </div>

    <div class="page-tools">
      <input
        v-model="catalog.relicQuery"
        class="input"
        id="relics-search"
        type="text"
        placeholder="搜索遗物或奖励…"
      />
      <select v-model="refine" class="input" id="relics-refine" aria-label="精炼等级">
        <option v-for="o in REFINE_OPTIONS" :key="o.value" :value="o.value">{{ o.label }}</option>
      </select>
      <RouterLink class="btn btn-secondary" :to="{ name: 'wfh-relic-lookup' }">按物品检索</RouterLink>
      <div class="spacer"></div>
      <span class="meta" id="relics-count">{{ list.length }} / {{ totalCount }}</span>
    </div>

    <div class="db-grid relics" id="relics-grid">
      <RelicCard v-for="r in list" :key="r.uniqueName" :relic="r" />
      <p v-if="!list.length" class="db-empty">没有匹配的遗物，或本地数据尚未同步。</p>
    </div>
  </section>
</template>
