<script setup lang="ts">
import { computed } from 'vue'
import type { RawWorldState } from '@/api/world_state'
import WorldStatePanel from './WorldStatePanel.vue'
import CountDown from '@/components/CountDown.vue'

const props = defineProps<{ rawWorldState: RawWorldState | undefined; icon?: string }>()
const emit = defineEmits<{ timeUp: [] }>()

const sp = computed(() => props.rawWorldState?.SteelPath)

/**
 * 奖励名：后端只给物品名（语言键解析后的文本），数量前缀在这里按 `count` 拼，
 * 以前是把手写的中文名（"50,000 赤毒"）直接显示。
 */
function rewardLabel(reward: { name: string; count?: number }): string {
  const count = reward.count ?? 1
  return count > 1 ? `${count.toLocaleString('zh-CN')} × ${reward.name}` : reward.name
}
</script>

<template>
  <WorldStatePanel :title="'钢铁之路每周'" :icon="props.icon">
    <div v-if="!sp" class="ws-empty">暂无钢铁之路轮换</div>
    <div v-else class="ws-row">
      <div class="ws-row-title fs-16 fw-600">{{ rewardLabel(sp.current_reward) }}</div>
      <div class="meta">{{ sp.current_reward.cost }} 钢铁精华</div>
      <div class="mt-xs"><CountDown :time="sp.Expiry" @hit-zero="emit('timeUp')" />轮换</div>
    </div>
  </WorldStatePanel>
</template>
