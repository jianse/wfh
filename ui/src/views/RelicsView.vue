<script setup lang="ts">
import { computed, ref } from 'vue'
import { useORelics } from '@/util/localDB'
import { useCatalogStore } from '@/stores/catalog'
import { useRelicRows } from '@/lib/relic'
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

const mapped = useRelicRows(relics)

const list = computed(() => {
  const q = catalog.relicQuery.trim().toLowerCase()
  return mapped.value.filter((r) => {
    if (tier.value !== 'Any' && r.tier !== tier.value) return false
    if (q && !(r.name + r.rewards.map((x) => x.name_t).join(' ')).toLowerCase().includes(q))
      return false
    return true
  })
})

const totalCount = computed(() => mapped.value.length)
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
