// The web app's design system (crates/common/static/app.css, Dec 2026 redesign), for the phone:
// violet lead, lilac glow, sand spark, mint for available, rounded cards and capsule controls.
import { useColorScheme } from 'react-native';

const light = {
  bg: '#fbfaff',
  surface: '#ffffff',
  surface2: '#f6f3fe',
  ink: '#1b1530',
  muted: '#6d6585',
  line: '#e9e4f6',
  lineStrong: '#d6ccef',
  accent: '#6c4fd8',
  accentDeep: '#3d2a8a',
  accentInk: '#ffffff',
  accentSoft: '#f1ecff',
  lilac: '#c3b1f6',
  sand: '#f0c46e',
  mint: '#178a46',
  mintSoft: '#e3f6ea',
  glow: 'rgba(108, 79, 216, 0.28)',
  primary: '#6c4fd8',
  primaryInk: '#ffffff',
  danger: '#b3261e',
  dangerSoft: '#fdecea',
  warn: '#8a5a00',
  warnSoft: '#fdf3dd',
  sold: '#5b5770',
  soldSoft: '#eeedf2',
};

export type Colors = typeof light;

const dark: Colors = {
  bg: '#0d0a18',
  surface: '#161127',
  surface2: '#1c1631',
  ink: '#ece8f8',
  muted: '#a59dc0',
  line: '#2a2345',
  lineStrong: '#3d345f',
  accent: '#b49cf5',
  accentDeep: '#d5c8fb',
  accentInk: '#110d1f',
  accentSoft: '#2a2150',
  lilac: '#a68bef',
  sand: '#f0c46e',
  mint: '#4cd387',
  mintSoft: '#14301f',
  glow: 'rgba(166, 139, 239, 0.32)',
  primary: '#6c4fd8',
  primaryInk: '#ffffff',
  danger: '#f2a49d',
  dangerSoft: '#3a1a1c',
  warn: '#f0c46e',
  warnSoft: '#3a2c10',
  sold: '#b9b3cc',
  soldSoft: '#2a263a',
};

export function useColors(): Colors {
  return useColorScheme() === 'dark' ? dark : light;
}

export const fonts = {
  body: 'IBMPlexSansArabic_400Regular',
  medium: 'IBMPlexSansArabic_500Medium',
  bold: 'IBMPlexSansArabic_700Bold',
  display: 'Alexandria_800ExtraBold',
};

/** Card corners. */
export const radius = 22;
/** Capsule buttons, inputs and pills. */
export const pill = 999;
/** Ease of the web's capsule hover (cubic-bezier(.76,0,.24,1)). */
export const easeInOut = [0.76, 0, 0.24, 1] as const;

/** Badge colours per status, like the web table. */
export function statusColors(c: Colors, status: string) {
  if (status === 'sold') return { bg: c.soldSoft, fg: c.sold };
  if (status === 'reserved') return { bg: c.warnSoft, fg: c.warn };
  return { bg: c.mintSoft, fg: c.mint };
}
