// Small building blocks in the redesign style: capsule buttons, pill inputs, labels, notes.
import { useRef, type ReactNode } from 'react';
import {
  ActivityIndicator,
  Animated,
  Easing,
  Pressable,
  StyleSheet,
  Text,
  TextInput,
  View,
  type TextInputProps,
  type TextProps,
} from 'react-native';

import { easeInOut, fonts, pill, useColors } from '../lib/theme';
import { Sheen } from './Liquid';

export function T({ style, ...p }: TextProps) {
  const c = useColors();
  return <Text {...p} style={[{ color: c.ink, fontFamily: fonts.body, fontSize: 16, writingDirection: 'rtl' }, style]} />;
}

export function Title({ children }: { children: ReactNode }) {
  return (
    <T style={{ fontFamily: fonts.display, fontSize: 28, lineHeight: 42 }} accessibilityRole="header">
      {children}
    </T>
  );
}

type ButtonProps = {
  label: string;
  onPress: () => void;
  kind?: 'primary' | 'cta' | 'outline' | 'danger';
  busy?: boolean;
  disabled?: boolean;
  testID?: string;
};

const press = Easing.bezier(...easeInOut);

/**
 * Capsule button. Primary is violet with a soft glow and a light sweeping
 * across it (the web's rim light); cta is the lilac-to-white gradient.
 * Pressing sinks it to 97% with the web's ease.
 */
export function Button({ label, onPress, kind = 'primary', busy, disabled, testID }: ButtonProps) {
  const c = useColors();
  const scale = useRef(new Animated.Value(1)).current;
  const to = (v: number) => Animated.timing(scale, { toValue: v, duration: 220, easing: press, useNativeDriver: true }).start();
  const bg =
    kind === 'primary' ? c.primary : kind === 'cta' ? '#ffffff' : kind === 'danger' ? c.dangerSoft : c.surface;
  const fg = kind === 'primary' ? c.primaryInk : kind === 'cta' ? '#1b1530' : kind === 'danger' ? c.danger : c.ink;
  const border = kind === 'outline' ? c.lineStrong : kind === 'danger' ? c.danger : kind === 'cta' ? '#ffffff' : bg;
  const lit = (kind === 'primary' || kind === 'cta') && !disabled;
  return (
    <Pressable
      testID={testID}
      accessibilityRole="button"
      accessibilityState={{ disabled: !!(disabled || busy), busy: !!busy }}
      disabled={disabled || busy}
      onPress={onPress}
      onPressIn={() => to(0.97)}
      onPressOut={() => to(1)}>
      <Animated.View
        style={[
          styles.button,
          {
            backgroundColor: bg,
            borderColor: border,
            opacity: disabled ? 0.5 : 1,
            transform: [{ scale }],
          },
          kind === 'cta' && { backgroundImage: 'linear-gradient(15deg, #c3b1f6 0%, #ffffff 100%)' },
          lit && { boxShadow: `0 10px 24px -10px ${c.glow}` },
        ]}>
        {lit ? <Sheen color={kind === 'cta' ? 'rgba(255,255,255,0.9)' : 'rgba(255,255,255,0.35)'} /> : null}
        {busy ? (
          <ActivityIndicator color={fg} />
        ) : (
          <Text style={{ color: fg, fontFamily: fonts.bold, fontSize: 17 }}>{label}</Text>
        )}
      </Animated.View>
    </Pressable>
  );
}

export function Field({ label, ...p }: TextInputProps & { label?: string }) {
  const c = useColors();
  return (
    <View style={{ gap: 6 }}>
      {label ? <T style={{ fontFamily: fonts.medium, fontSize: 15 }}>{label}</T> : null}
      <TextInput
        placeholderTextColor={c.muted}
        accessibilityLabel={label ?? p.placeholder}
        {...p}
        style={[
          styles.input,
          { backgroundColor: c.surface, borderColor: c.lineStrong, color: c.ink, fontFamily: fonts.body },
          p.multiline && { minHeight: 96, textAlignVertical: 'top', borderRadius: 18 },
          p.style,
        ]}
      />
    </View>
  );
}

export function Note({ kind = 'error', children }: { kind?: 'error' | 'info'; children: ReactNode }) {
  const c = useColors();
  const bg = kind === 'error' ? c.dangerSoft : c.accentSoft;
  const fg = kind === 'error' ? c.danger : c.accentDeep;
  const edge = kind === 'error' ? c.danger : c.accent;
  return (
    <View
      accessibilityRole="alert"
      style={{ backgroundColor: bg, borderStartWidth: 3, borderStartColor: edge, padding: 12, borderRadius: 14 }}>
      <T style={{ color: fg }}>{children}</T>
    </View>
  );
}

const styles = StyleSheet.create({
  button: {
    minHeight: 52,
    borderRadius: pill,
    borderWidth: 1,
    alignItems: 'center',
    justifyContent: 'center',
    paddingHorizontal: 20,
    overflow: 'hidden',
  },
  input: {
    writingDirection: 'rtl',
    minHeight: 52,
    borderWidth: 1,
    borderRadius: pill,
    paddingHorizontal: 18,
    paddingVertical: 10,
    fontSize: 17,
  },
});
