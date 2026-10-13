<template>
  <ItemImage :unique-name="item.icon" />
  <span>{{ item.name }}</span>
  <span v-if="count"> X {{ count * item.fusionPoints }}</span>
</template>

<script lang="ts" setup>
import type { FusionBundle } from '@/util/localDB'
import ItemImage from './ItemImage.vue'

defineProps<{
  item: FusionBundle
  count?: number
}>()
</script>
