// First-run state and small motion helpers for the onboarding.
//
// Two flags, kept on the phone:
// - the intro (splash + three slides) shows once, before the first sign-in;
// - the setup (notifications, then "add your first listing") shows once for a
//   new account. Until it is done we do not ask for notification permission,
//   so the person sees why before the system prompt.
import { useEffect, useState } from 'react';

import { useReducedMotion } from '../components/Liquid';
import * as storage from './storage';

const INTRO_KEY = 'aqrgo.intro';
const SETUP_KEY = 'aqrgo.setup';

/** What the person chose on the notifications step. */
export type PushChoice = 'asked' | 'later';

export async function introSeen(): Promise<boolean> {
  return (await storage.getItem(INTRO_KEY).catch(() => null)) === '1';
}

export async function markIntroSeen(): Promise<void> {
  await storage.setItem(INTRO_KEY, '1').catch(() => {});
}

/** null until the setup is done on this phone. */
export async function setupChoice(): Promise<PushChoice | null> {
  const v = await storage.getItem(SETUP_KEY).catch(() => null);
  return v === 'asked' || v === 'later' ? v : null;
}

export async function saveSetupChoice(choice: PushChoice): Promise<void> {
  await storage.setItem(SETUP_KEY, choice).catch(() => {});
}

/**
 * Counts 0, 1, 2 … up to `max`, one step every `ms` while `run` is true;
 * starts again from 0 each time `run` turns on. With reduced motion it jumps
 * straight to `max`, so every illustration shows its finished state.
 */
export function useTicker(run: boolean, max: number, ms = 110): number {
  const reduced = useReducedMotion();
  const [t, setT] = useState(0);
  useEffect(() => {
    if (!run) {
      setT(0);
      return;
    }
    if (reduced) {
      setT(max);
      return;
    }
    setT(0);
    const id = setInterval(() => {
      setT((v) => {
        if (v >= max) {
          clearInterval(id);
          return v;
        }
        return v + 1;
      });
    }, ms);
    return () => clearInterval(id);
  }, [run, max, ms, reduced]);
  return t;
}

/**
 * Where the sliding thumb of a segmented control sits: the distance from the
 * control's START edge (right in Arabic) and its width. Segments share the
 * inner width equally. Measured from the start edge, not from the left, so it
 * is right in RTL on iOS, Android and the web alike.
 */
export function segmentSpot(index: number, width: number, count: number, pad: number) {
  const seg = Math.max(0, (width - pad * 2) / count);
  return { start: pad + index * seg, width: seg };
}
