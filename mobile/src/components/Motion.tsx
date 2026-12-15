// Small entrance animations for the onboarding, all on the native driver
// (opacity and transforms only) and all skipped with reduced motion.
import { useEffect, useRef, type ReactNode } from 'react';
import { Animated, Easing, View, type StyleProp, type ViewStyle } from 'react-native';

import { pill, useColors } from '../lib/theme';
import { useReducedMotion } from './Liquid';

const outExpo = Easing.bezier(0.16, 1, 0.3, 1);

type Props = { children?: ReactNode; style?: StyleProp<ViewStyle>; delay?: number; testID?: string };

/** Grows in from 86% with a little overshoot (chips, bubbles, badges). */
export function Pop({ children, style, delay = 0, testID }: Props) {
  const reduced = useReducedMotion();
  const v = useRef(new Animated.Value(reduced ? 1 : 0)).current;
  useEffect(() => {
    if (reduced) return v.setValue(1);
    const a = Animated.spring(v, { toValue: 1, delay, speed: 14, bounciness: 9, useNativeDriver: true });
    a.start();
    return () => a.stop();
  }, [v, delay, reduced]);
  const scale = v.interpolate({ inputRange: [0, 1], outputRange: [0.86, 1] });
  return (
    <Animated.View testID={testID} style={[style, { opacity: v.interpolate({ inputRange: [0, 0.6, 1], outputRange: [0, 1, 1] }), transform: [{ scale }] }]}>
      {children}
    </Animated.View>
  );
}

/**
 * Slides in from `dx`/`dy` points away while fading in. Forward in Arabic is
 * from the left, so screens that move the story on use a negative `dx`.
 */
export function Rise({ children, style, delay = 0, dx = 0, dy = 14, duration = 600, testID }: Props & { dx?: number; dy?: number; duration?: number }) {
  const reduced = useReducedMotion();
  const v = useRef(new Animated.Value(reduced ? 1 : 0)).current;
  useEffect(() => {
    if (reduced) return v.setValue(1);
    const a = Animated.timing(v, { toValue: 1, delay, duration, easing: outExpo, useNativeDriver: true });
    a.start();
    return () => a.stop();
  }, [v, delay, duration, reduced]);
  const translateX = v.interpolate({ inputRange: [0, 1], outputRange: [dx, 0] });
  const translateY = v.interpolate({ inputRange: [0, 1], outputRange: [dy, 0] });
  return (
    <Animated.View testID={testID} style={[style, { opacity: v, transform: [{ translateX }, { translateY }] }]}>
      {children}
    </Animated.View>
  );
}

/** Three dots that blink one after the other: "the bot is typing". */
export function TypingDots() {
  const c = useColors();
  const reduced = useReducedMotion();
  const v = useRef(new Animated.Value(0)).current;
  useEffect(() => {
    if (reduced) return;
    const a = Animated.loop(Animated.timing(v, { toValue: 1, duration: 900, easing: Easing.linear, useNativeDriver: true }));
    a.start();
    return () => a.stop();
  }, [v, reduced]);
  return (
    <View style={{ flexDirection: 'row', gap: 4, paddingVertical: 4 }}>
      {[0, 1, 2].map((i) => (
        <Animated.View
          key={i}
          style={{
            width: 6,
            height: 6,
            borderRadius: 6,
            backgroundColor: c.accent,
            opacity: reduced
              ? 0.6
              : v.interpolate({ inputRange: [0, (i + 0.5) / 4, (i + 1.5) / 4, 1], outputRange: [0.25, 1, 0.25, 0.25] }),
          }}
        />
      ))}
    </View>
  );
}

/** A page dot that stretches into a capsule when it is the current page. */
export function PageDot({ on }: { on: boolean }) {
  const c = useColors();
  const w = useRef(new Animated.Value(on ? 24 : 8)).current;
  useEffect(() => {
    Animated.timing(w, { toValue: on ? 24 : 8, duration: 380, easing: Easing.bezier(0.76, 0, 0.24, 1), useNativeDriver: false }).start();
  }, [w, on]);
  return <Animated.View style={{ height: 8, width: w, borderRadius: pill, backgroundColor: on ? c.accent : c.lineStrong }} />;
}

/** A bell that rings every couple of seconds. */
export function RingingBell({ children }: { children: ReactNode }) {
  const reduced = useReducedMotion();
  const v = useRef(new Animated.Value(0)).current;
  useEffect(() => {
    if (reduced) return;
    const swing = (to: number) => Animated.timing(v, { toValue: to, duration: 110, easing: Easing.inOut(Easing.quad), useNativeDriver: true });
    const a = Animated.loop(Animated.sequence([swing(1), swing(-1), swing(1), swing(-1), swing(0), Animated.delay(1300)]));
    a.start();
    return () => a.stop();
  }, [v, reduced]);
  const rotate = v.interpolate({ inputRange: [-1, 1], outputRange: ['-16deg', '16deg'] });
  return <Animated.View style={{ transform: [{ rotate }] }}>{children}</Animated.View>;
}
