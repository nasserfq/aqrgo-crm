// The web's moving surfaces for the phone: the liquid gradient box (a slowly
// turning blend of lilac, violet and sand with a sheen sweeping over it) and
// the light that sweeps across primary buttons. Both stop when the phone asks
// for reduced motion.
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { AccessibilityInfo, Animated, Easing, StyleSheet, View, type StyleProp, type ViewStyle } from 'react-native';

import { radius, useColors } from '../lib/theme';

export function useReducedMotion() {
  const [reduced, setReduced] = useState(false);
  useEffect(() => {
    let live = true;
    AccessibilityInfo.isReduceMotionEnabled?.().then((v) => live && setReduced(!!v)).catch(() => {});
    const sub = AccessibilityInfo.addEventListener?.('reduceMotionChanged', setReduced);
    return () => {
      live = false;
      sub?.remove();
    };
  }, []);
  return reduced;
}

function useLoop(duration: number, run: boolean, bounce = false) {
  const v = useRef(new Animated.Value(0)).current;
  useEffect(() => {
    if (!run) return;
    const one = Animated.timing(v, { toValue: 1, duration, easing: bounce ? Easing.inOut(Easing.ease) : Easing.linear, useNativeDriver: true });
    const anim = Animated.loop(
      bounce
        ? Animated.sequence([one, Animated.timing(v, { toValue: 0, duration, easing: Easing.inOut(Easing.ease), useNativeDriver: true })])
        : one,
    );
    anim.start();
    return () => anim.stop();
  }, [v, duration, run, bounce]);
  return v;
}

/** A soft band of light that sweeps across its parent, back and forth. */
export function Sheen({ color = 'rgba(255,255,255,0.35)', duration = 2600 }: { color?: string; duration?: number }) {
  const reduced = useReducedMotion();
  const t = useLoop(duration, !reduced, true);
  if (reduced) return null;
  const translateX = t.interpolate({ inputRange: [0, 1], outputRange: [-260, 260] });
  return (
    <Animated.View
      pointerEvents="none"
      style={[
        StyleSheet.absoluteFill,
        {
          width: 140,
          left: '50%',
          marginLeft: -70,
          backgroundImage: `linear-gradient(100deg, rgba(255,255,255,0) 0%, ${color} 50%, rgba(255,255,255,0) 100%)`,
          transform: [{ translateX }, { skewX: '-18deg' }],
        },
      ]}
    />
  );
}

/** A rounded box whose background flows like the web's `.liquid` boxes. */
export function LiquidBox({
  children,
  style,
  delay = 0,
  testID,
}: {
  children?: ReactNode;
  style?: StyleProp<ViewStyle>;
  delay?: number;
  testID?: string;
}) {
  const c = useColors();
  const reduced = useReducedMotion();
  const turn = useLoop(14000 + delay, !reduced);
  const rotate = turn.interpolate({ inputRange: [0, 1], outputRange: ['0deg', '360deg'] });
  const dark = c.bg === '#0d0a18';
  const blend = dark
    ? 'radial-gradient(circle at 30% 30%, rgba(166,139,239,0.55) 0%, rgba(166,139,239,0) 45%), radial-gradient(circle at 75% 60%, rgba(108,79,216,0.6) 0%, rgba(108,79,216,0) 50%), radial-gradient(circle at 40% 80%, rgba(240,196,110,0.25) 0%, rgba(240,196,110,0) 40%)'
    : 'radial-gradient(circle at 30% 30%, rgba(195,177,246,0.95) 0%, rgba(195,177,246,0) 45%), radial-gradient(circle at 75% 60%, rgba(108,79,216,0.45) 0%, rgba(108,79,216,0) 50%), radial-gradient(circle at 40% 80%, rgba(240,196,110,0.45) 0%, rgba(240,196,110,0) 40%)';
  return (
    <View
      testID={testID}
      style={[
        { borderRadius: radius, overflow: 'hidden', backgroundColor: dark ? '#1c1631' : '#f1ecff', borderWidth: 1, borderColor: c.line },
        style,
      ]}>
      <Animated.View
        pointerEvents="none"
        style={{ position: 'absolute', top: '-50%', left: '-50%', width: '200%', height: '200%', backgroundImage: blend, transform: [{ rotate }] }}
      />
      <Sheen color={dark ? 'rgba(255,255,255,0.08)' : 'rgba(255,255,255,0.45)'} duration={5200} />
      {children}
    </View>
  );
}
