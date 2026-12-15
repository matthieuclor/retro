export declare const ACCESSORIES: {
  readonly NONE: 0
  readonly CONTROLLER_PAK: 1
  readonly RUMBLE_PAK: 2
}

export type Accessory = (typeof ACCESSORIES)[keyof typeof ACCESSORIES]

export declare const SCALE_AUTO: 'auto'

export type Scale = 1 | 2 | 4 | 8

export type ScaleMode = Scale | typeof SCALE_AUTO

export type Renderer = {
  gpu: boolean
  scales: Scale[]
}

export type ScaleChange = {
  mode: ScaleMode
  scale: Scale
}

export type Control =
  | 'a' | 'b' | 'z' | 'l' | 'r' | 'start'
  | 'dpadUp' | 'dpadDown' | 'dpadLeft' | 'dpadRight'
  | 'stickLeft' | 'stickRight' | 'stickUp' | 'stickDown'
  | 'cLeft' | 'cRight' | 'cUp' | 'cDown'

export type ControlTarget = { button: number } | { axis: number; direction: -1 | 1 }

export type Bindings = Partial<Record<Control, string>>

export type Keys = {
  buttons: Record<string, number>
  axes: Record<string, [number, number]>
}

export type Stats = {
  type: 'stats'
  fieldsPerSecond: number
  speed: number
  average: number
  worst: number
  budget: number
  framesPerSecond: number
  audio: number
  gapsPerSecond: number
  clock: 'audio' | 'time'
  width: number
  height: number
  gpu: boolean
  scale: Scale
  mode: ScaleMode
  gpuTime: number
}

export type PlayerOptions = {
  canvas: HTMLCanvasElement
  keys?: Keys
  accessory?: Accessory
  gpu?: boolean
  scale?: ScaleMode
  onStatus?: (text: string) => void
  onRenderer?: (renderer: Renderer) => void
  onScale?: (change: ScaleChange) => void
  onStats?: (stats: Stats) => void
  onSave?: (bytes: Uint8Array) => void
  onPak?: (bytes: Uint8Array) => void
}

export type LoadOptions = {
  name?: string
  save?: ArrayBuffer | Uint8Array | null
  pak?: ArrayBuffer | Uint8Array | null
}

export type Player = {
  load: (rom: ArrayBuffer | Blob, options?: LoadOptions) => Promise<void>
  setKeys: (keys: Keys) => void
  setAccessory: (kind: Accessory) => void
  setScale: (mode: ScaleMode) => void
  stop: () => Promise<void>
}

export declare const CONTROLS: Readonly<Record<Control, ControlTarget>>
export declare const DEFAULT_BINDINGS: Readonly<Record<Control, string>>
export declare const DEFAULT_KEYS: Keys
export declare function keymap(bindings: Bindings): Keys
export declare function supported(): boolean
export declare function createPlayer(options: PlayerOptions): Player
