<script setup lang="ts">
import { rarityIcon, relicTierLabel, type RelicRow } from '@/lib/relic'
// import { useAuthStore } from '@/stores/auth'
// import { useUiStore } from '@/stores/ui'
// import RelicTransDialog from '@/components/dialogs/RelicTransDialog.vue'

const props = defineProps<{
  relic: RelicRow
  /** 命中的奖励 uniqueName 集合，用于高亮 */
  matched?: Set<string>
}>()

// const auth = useAuthStore()
// const ui = useUiStore()

const isMatched = (uniqueName: string) => props.matched?.has(uniqueName) ?? false
</script>

<template>
  <article class="db-card relics" :data-tier="relic.tier">
    <div class="db-media icon">
      <img :src="relic.img" :alt="relic.name" loading="lazy" />
      <!-- <button
        v-if="auth.canAdmin"
        class="icon-btn relic-edit"
        title="编辑译文"
        @click="ui.openDialog(RelicTransDialog, { relicName: relic.name, rewards: relic.rewards })"
      >
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6">
          <path d="M4 20h4L19 9l-4-4L4 16v4z" />
          <path d="M14 6l4 4" />
        </svg>
      </button> -->
    </div>
    <div class="db-body">
      <div class="db-name">
        <span class="h3">{{ relic.name }}</span>
      </div>
      <div class="db-meta">
        <span class="db-rarity">{{ relicTierLabel(relic.tier) }} 纪元</span>
      </div>
      <ul class="relic-rewards">
        <li
          v-for="reward in relic.rewards"
          :key="reward.rewardName"
          :class="{ 'is-match': isMatched(reward.uniqueName) }"
        >
          <img
            v-if="rarityIcon(reward.rarity)"
            class="relic-rarity"
            :src="rarityIcon(reward.rarity)"
            :alt="reward.rarity"
          />
          <span class="relic-rname">
            <span v-if="reward.itemCount > 1">{{ reward.itemCount }} × </span
            >{{ reward.name }}
          </span>
          <span v-if="reward.primeSellingPrice != null" class="relic-price">{{
            reward.primeSellingPrice
          }}</span>
        </li>
      </ul>
    </div>
  </article>
</template>

<style scoped>
.relic-rewards {
  list-style: none;
  margin: 0.5rem 0 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12px;
}
.relic-rewards li {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: 4px;
  padding: 1px 4px;
  margin: 0 -4px;
}
.relic-rewards li.is-match {
  background: color-mix(in oklch, var(--accent) 18%, transparent);
  color: var(--fg);
  font-weight: 600;
}
.relic-rarity {
  height: 14px;
  width: 14px;
  flex: none;
}
.relic-rname {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.relic-price {
  font-weight: 700;
}
.db-media {
  position: relative;
}
.relic-edit {
  position: absolute;
  top: 6px;
  right: 6px;
}
</style>
