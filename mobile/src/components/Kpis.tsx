// The web's counters above the table: four tiles (all, available, reserved,
// sold), the first one a liquid box, each with a bar that grows to its share.
import { useEffect, useRef } from 'react';
import { Animated, Easing, View } from 'react-native';

import type { Listing } from '../lib/api';
import { fonts, radius, useColors, type Colors } from '../lib/theme';
import { LiquidBox } from './Liquid';
import { T } from './ui';

export function countByStatus(rows: Pick<Listing, 'status'>[]) {
  const n = (s: string) => rows.filter((r) => r.status === s).length;
  return { all: rows.length, available: n('available'), reserved: n('reserved'), sold: n('sold') };
}

function Bar({ share, color }: { share: number; color: string }) {
  const c = useColors();
  const w = useRef(new Animated.Value(0)).current;
  useEffect(() => {
    Animated.timing(w, { toValue: share, duration: 900, easing: Easing.bezier(0.16, 1, 0.3, 1), useNativeDriver: false }).start();
  }, [w, share]);
  return (
    <View style={{ height: 4, borderRadius: 4, backgroundColor: c.line, overflow: 'hidden' }}>
      <Animated.View
        style={{ height: 4, borderRadius: 4, backgroundColor: color, width: w.interpolate({ inputRange: [0, 1], outputRange: ['0%', '100%'] }) }}
      />
    </View>
  );
}

function Tile({ label, value, share, color, liquid, testID }: { label: string; value: number; share: number; color: string; liquid?: boolean; testID: string }) {
  const c = useColors();
  const body = (
    <View style={{ padding: 14, gap: 6 }}>
      <View style={{ flexDirection: 'row', alignItems: 'center', gap: 6 }}>
        <View style={{ width: 7, height: 7, borderRadius: 7, backgroundColor: color }} />
        <T style={{ color: c.muted, fontSize: 13 }}>{label}</T>
      </View>
      <T style={{ fontFamily: fonts.display, fontSize: 30, lineHeight: 40 }}>{value}</T>
      <Bar share={share} color={color} />
    </View>
  );
  const box = { flexGrow: 1, flexBasis: '45%' } as const;
  return liquid ? (
    <LiquidBox testID={testID} style={box}>
      {body}
    </LiquidBox>
  ) : (
    <View testID={testID} style={[box, { backgroundColor: c.surface, borderRadius: radius, borderWidth: 1, borderColor: c.line }]}>
      {body}
    </View>
  );
}

export function Kpis({ counts }: { counts: ReturnType<typeof countByStatus> }) {
  const c: Colors = useColors();
  const share = (n: number) => (counts.all ? n / counts.all : 0);
  return (
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 10 }}>
      <Tile testID="kpi-all" label="كل العروض" value={counts.all} share={counts.all ? 1 : 0} color={c.accent} liquid />
      <Tile testID="kpi-available" label="متاح" value={counts.available} share={share(counts.available)} color={c.accent} />
      <Tile testID="kpi-reserved" label="محجوز" value={counts.reserved} share={share(counts.reserved)} color={c.accent} />
      <Tile testID="kpi-sold" label="مباع" value={counts.sold} share={share(counts.sold)} color={c.accent} />
    </View>
  );
}
