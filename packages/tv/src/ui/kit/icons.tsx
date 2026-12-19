import {
  ArrowDownWideNarrow,
  ArrowLeft,
  ArrowRight,
  ArrowUpDown,
  ArrowUpNarrowWide,
  AudioLines,
  Ban,
  Bell,
  BellOff,
  BookmarkCheck,
  BookmarkPlus,
  Calendar,
  Captions,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronsRight,
  ChevronUp,
  CircleAlert,
  CircleCheck,
  CircleX,
  Clapperboard,
  Clock,
  Compass,
  Delete,
  Disc3,
  Download,
  Droplet,
  Ellipsis,
  EyeOff,
  FastForward,
  Film,
  Funnel,
  Gauge,
  Globe,
  GripVertical,
  History,
  House,
  Inbox,
  Info,
  Languages,
  Layers,
  List,
  ListMusic,
  ListOrdered,
  ListPlus,
  ListVideo,
  Lock,
  LogOut,
  Monitor,
  Music,
  Palette,
  Pause,
  Pencil,
  Play,
  Plus,
  Radio,
  RefreshCw,
  Repeat,
  Repeat1,
  RotateCcw,
  Save,
  Search,
  Server,
  ServerOff,
  Settings,
  Shuffle,
  SkipBack,
  SkipForward,
  SlidersHorizontal,
  Star,
  Tag,
  Timer,
  Trash2,
  Tv,
  TvMinimal,
  UserRound,
  Users,
  WifiOff,
  X,
  type IconNode,
} from "lucide";

/**
 * A finger to the lips, Pley's own drawing on Lucide's grid: the mark of a
 * title whose spoilers are hidden. The web app and the native Samsung app
 * draw the same paths.
 */
const Shush: IconNode = [
  // The finger and the fist under it, knuckles out.
  ["path", { d: "M10 21V5a2 2 0 0 1 4 0v8h2.5a1.33 1.33 0 0 1 0 2.67a1.33 1.33 0 0 1 0 2.67a1.33 1.33 0 0 1 0 2.66Z" }],
  ["path", { d: "M14 15.67h2.5M14 18.33h2.5" }],
  // The lips either side of it, and the line between them.
  ["path", { d: "M10 7.6C8.9 6.6 8 5.8 6.7 5.8c-1.8 0-3.4 2-4.95 4.7c1.6 3.2 4.6 5.4 8.25 5.6" }],
  ["path", { d: "M14 7.6c1.1-1 2-1.8 3.3-1.8c1.8 0 3.4 2 4.95 4.7c-1.2 1.75-2.65 2.9-4.5 3.4" }],
  ["path", { d: "M5.5 11.1q2.25.3 4.5.25M14 11.35q2.25-.05 4.5-.3" }],
];

const ICONS = {
  "arrow-down-wide-narrow": ArrowDownWideNarrow,
  "arrow-left": ArrowLeft,
  "arrow-right": ArrowRight,
  "arrow-up-down": ArrowUpDown,
  "arrow-up-narrow-wide": ArrowUpNarrowWide,
  "audio-lines": AudioLines,
  ban: Ban,
  bell: Bell,
  "bell-off": BellOff,
  "bookmark-check": BookmarkCheck,
  "bookmark-plus": BookmarkPlus,
  calendar: Calendar,
  captions: Captions,
  check: Check,
  "chevron-down": ChevronDown,
  "chevron-left": ChevronLeft,
  "chevron-right": ChevronRight,
  "chevron-up": ChevronUp,
  "chevrons-right": ChevronsRight,
  "circle-alert": CircleAlert,
  "circle-check": CircleCheck,
  "circle-x": CircleX,
  clapperboard: Clapperboard,
  clock: Clock,
  compass: Compass,
  delete: Delete,
  "disc-3": Disc3,
  download: Download,
  droplet: Droplet,
  ellipsis: Ellipsis,
  "eye-off": EyeOff,
  "fast-forward": FastForward,
  film: Film,
  funnel: Funnel,
  gauge: Gauge,
  globe: Globe,
  "grip-vertical": GripVertical,
  history: History,
  house: House,
  inbox: Inbox,
  info: Info,
  languages: Languages,
  layers: Layers,
  list: List,
  "list-music": ListMusic,
  "list-ordered": ListOrdered,
  "list-plus": ListPlus,
  "list-video": ListVideo,
  lock: Lock,
  "log-out": LogOut,
  monitor: Monitor,
  music: Music,
  palette: Palette,
  pause: Pause,
  pencil: Pencil,
  play: Play,
  plus: Plus,
  radio: Radio,
  "refresh-cw": RefreshCw,
  repeat: Repeat,
  "repeat-1": Repeat1,
  "rotate-ccw": RotateCcw,
  save: Save,
  search: Search,
  server: Server,
  "server-off": ServerOff,
  settings: Settings,
  shuffle: Shuffle,
  shush: Shush,
  "skip-back": SkipBack,
  "skip-forward": SkipForward,
  "sliders-horizontal": SlidersHorizontal,
  star: Star,
  /** The star unfilled: not a favorite yet. */
  "star-outline": Star,
  tag: Tag,
  timer: Timer,
  "trash-2": Trash2,
  tv: Tv,
  "tv-minimal": TvMinimal,
  "user-round": UserRound,
  users: Users,
  "wifi-off": WifiOff,
  x: X,
} satisfies Record<string, IconNode>;

export type IconName = keyof typeof ICONS;

/** Drawn filled as well as stroked (the Android app's PleyIcons). */
const FILLED: IconName[] = ["play", "pause", "skip-back", "skip-forward", "star"];

/** Drawn at 2 units whatever their size: their lines are close, and thicker strokes run them together. */
const FINE: IconName[] = ["shush"];

/**
 * A Lucide icon on its 24 grid, stroked with round caps and joins, the
 * stroke thinner as the icon grows: 2 + (24 − size)/16 units, within 1.5–2.5.
 */
export function Icon(props: { name: IconName; size?: number; class?: string; color?: string }) {
  const size = props.size ?? 20;
  const stroke = FINE.indexOf(props.name) >= 0 ? 2 : Math.max(1.5, Math.min(2.5, 2 + (24 - size) / 16));
  const node = ICONS[props.name];
  const filled = FILLED.indexOf(props.name) >= 0;
  return (
    <svg
      class={`icon ${props.class ?? ""}`}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill={filled ? "currentColor" : "none"}
      stroke="currentColor"
      stroke-width={stroke}
      stroke-linecap="round"
      stroke-linejoin="round"
      style={props.color ? { color: props.color } : undefined}
      aria-hidden="true"
    >
      {node.map(([tag, attrs], i) => {
        const Tag = tag as "path";
        return <Tag key={i} {...(attrs as Record<string, string>)} />;
      })}
    </svg>
  );
}
