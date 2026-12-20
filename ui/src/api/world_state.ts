import http, { type BizResp, type CustomRequestConfig } from './index.ts'

export interface WorldState {
  cetusCycle: {
    state: 'day' | 'night'
    expiry: string
  }
  vallisCycle: {
    state: 'cold' | 'warm'
    expiry: string
  }
  cambionCycle: {
    active: 'fass' | 'vome'
    expiry: string
  }
  zarimanCycle: {
    state: 'corpus' | 'grineer'
    expiry: string
  }
  earthCycle: {
    state: 'day' | 'night'
    expiry: string
  }
  fissures: {
    id: string
    missionType: string
    tier: number
    // enemy: string
    node: string
    expiry: string
    expired: boolean
    isHard: boolean
    isStorm: boolean
    tierNum: string
  }[]
  voidTrader: {
    activation: string
    expiry: string
    active: boolean
    inventory: {
      item: string
      credits: number
      ducats: number
    }[]
    location: string
  }
  steelPath: {
    currentReward: {
      name: string
      cost: number
    }
    expiry: string
  }
  vaultTrader: {
    expiry: string
    active: boolean
    inventory: {
      item: string
      credits: number
      ducats: number
    }[]
  }
  dailyDeals: {
    item: string
    expiry: string
    originalPrice: number
    salePrice: number
  }[]
  archonHunt: {
    expiry: string
    missions: {
      node: string
      type: string
    }[]
  }
  sentientOutposts: {
    expiry: string
    mission: {
      node: string
      type: string
    }
  }
  sortie: {
    expiry: string
    variants: {
      node: string
      missionType: string
      modifier: string
    }[]
  }
  nightwave: {
    activeChallenges: {
      expiry: string
      isDaily: boolean
      isElite: boolean
      title: string
      reputation: number
      desc: string
      id: string
    }[]
  }
  invasions: {
    id: string
    count: number
    requiredRuns: number
    node: string
    completion: number
    attackingFaction: string
    attackerReward: {
      asString: string
    }
    defendingFaction: string
    defenderReward: {
      asString: string
    }
  }[]
  events: {
    id: string
    description: string
    node: string
    tooltip: string
    expiry: string
    health: number
  }[]
  alerts: {
    id: string
    mission: {
      node: string
      description: string
      type: string
      reward: {
        asString: string
      }
    }
    expiry: string
  }[]
}

export async function get_world_state() {
  const { data } = await http.get<BizResp<WorldState>>('/v1/public/world_state/current', {
    skipAuth: true,
  } as CustomRequestConfig)
  return data
}

export async function update_and_get() {
  const { data } = await http.get<BizResp<WorldState>>('/v1/authed/world_state/update')
  return data
}

export async function get_raw_world_state() {
  const { data } = await http.get<BizResp<RawWorldState>>('/v1/public/raw_world_state/parsed', {
    skipAuth: true,
  } as CustomRequestConfig)
  return data
}

export async function force_reload() {
  const { data } = await http.post<BizResp<RawWorldState>>(
    '/v1/authed/raw_world_state/reload',
    undefined,
    {
      timeout: 10000,
    },
  )
  return data
}

export interface RawWorldState {
  Time?: string
  BuildLabel?: string
  SentientOutpost: {
    activation: string
    expiry: string
    node: string
    node_name?: string
    mission_type?: string
  }
  SteelPath: {
    Expiry: string
    current_reward: {
      name: string
      cost: number
      count?: number
    }
  }
  Goals: {
    _id: string
    Desc: string
    Node?: string
    ToolTip: string
    Expiry: string
    Community?: boolean
    Count?: number
    Goal?: number
    Tag: string
    HealthPct: number
    VictimNode?: string
    InterimRewards?: Reward[]
    Reward?: Reward
  }[]
  Alerts: {
    _id: string
    Expiry: string
    MissionInfo: {
      location: string
      missionType: string
      missionReward: Reward
      descText: string
      faction?: string
      minEnemyLevel?: number
      maxEnemyLevel?: number
    }
    Tag: string
  }[]
  VoidTraders: {
    Node: string
    Activation: string
    Expiry: string
    Manifest: {
      ItemType: string
      ItemName: string
      PrimePrice: number
      RegularPrice: number
    }[]
  }[]
  SyndicateMissions: SyndicateMission[]
  ActiveMissions: {
    _id: string
    Hard: boolean
    Expiry: string
    Node: string
    MissionType: string
    Modifier: string
  }[]
  VoidStorms: {
    _id: string
    Node: string
    Activation: string
    Expiry: string
    ActiveMissionTier: string
  }[]
  DailyDeals: {
    Discount: number
    StoreItem: string
    StoreItemName: string
    AmountTotal: number
    OriginalPrice: number
    SalePrice: number
    Activation: string
    Expiry: string
  }[]
  LiteSorties: {
    _id: string
    Activation: string
    Expiry: string
    Reward: string
    Seed: number
    Boss: string
    BossName: string
    Missions: {
      missionType: string
      node: string
    }[]
  }[]
  Sorties: {
    _id: string
    Activation: string
    Expiry: string
    Reward: string
    Seed: number
    Boss: string
    ExtraDrops: string[]
    Variants: {
      missionType: string
      modifierType: string
      modifierName: string
      modifierDescription?: string
      node: string
      tileset: string
    }[]
  }[]
  PrimeVaultTraders: {
    _id: string
    Activation: string
    Expiry: string
    InitialStartDate: string
    Node: string
    Manifest: PVItem[]
    EvergreenManifest: PVItem[]
  }[]
  SeasonInfo: {
    ActiveChallenges: {
      _id: string
      Activation: string
      Expiry: string
      Daily?: boolean
      Challenge: string
      Name: string
      Desc: string
      Xp: number
    }[]
  }
  Invasions: Invasion[]
  Conquests: Conquest[]
  KnownCalendarSeasons: {
    Activation: string
    Expiry: string
    Season: string
    Days: HexDay[]
  }[]
  // EndlessXpChoices: EndlessXpChoice[]
  EndlessXpSchedule: {
    Activation?: string
    Expiry?: string
    CategoryChoices: EndlessXpChoice[]
  }[]
}

export type SyndicateMission = SyndicateMissionNormal | SyndicateMissionWithJobs

export interface SyndicateMissionNormal {
  _id: string
  Activation: string
  Expiry: string
  Nodes: string[]
  Tag: string
}

export interface SyndicateMissionWithJobs extends SyndicateMissionNormal {
  Tag: 'CetusSyndicate'
  Jobs: {
    jobType: string
    rewards: string
    masteryReq: number
    minEnemyLevel: number
    maxEnemyLevel: number
    xpAmounts: number[]
  }[]
}

export interface EndlessXpChoice {
  Category: 'EXC_NORMAL' | 'EXC_HARD'
  Choices: string[]
  ChoicesEx: string[]
}

export interface HexDay {
  day: number
  events: HexEvent[]
}

export type HexEvent =
  | {
      type: 'CET_BIRTHDAY'
      title: string
      desc: string
    }
  | {
      type: 'CET_CHALLENGE'
      challenge: string
      title: string
      desc: string
    }
  | {
      type: 'CET_REWARD'
      reward: string
      name: string
    }
  | {
      type: 'CET_UPGRADE'
      upgrade: string
      name: string
      desc: string
    }

export interface Conquest {
  Activation: string
  Expiry: string
  Type: string
  Missions: ConquestMission[]
  Variables: string[]
  TVariables: {
    name: string
    desc: string
  }[]
  RandomSeed: number
}

export interface ConquestMission {
  faction: string
  missionType: string
  difficulties: {
    type: 'CD_NORMAL' | 'CD_HARD'
    deviation: string
    deviationDesc: string
    risks: string[]
    tRisks: {
      name: string
      desc: string
    }[]
  }[]
}

export interface Reward {
  credits?: number
  xp?: number
  items?: string[]
  itemNames?: string[]
  countedItems?: {
    ItemType: string
    ItemName: string
    ItemCount: number
    ItemCountSum: number
  }[]
  randomizedItems?: string
}

interface PVItem {
  ItemType: string
  ItemName: string
  PrimePrice?: number
  RegularPrice?: number
}

export interface Invasion {
  _id: string
  Activation: string
  Faction: string
  DefenderFaction: string
  Node: string
  Count: number
  Goal: number
  LocTag: string
  Completed: boolean
  ChainID: string
  AttackerReward: Reward
  AttackerMissionInfo: {
    seed: number
    faction: string
  }
  DefenderReward: Reward
  DefenderMissionInfo: {
    seed: number
    faction: string
  }
}

export async function getBountyCycle() {
  return await http.get('/v1/public/raw_world_state/bounty_cycle')
}
