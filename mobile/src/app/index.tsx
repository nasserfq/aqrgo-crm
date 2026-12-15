// The table: search, status filter, one card per row, newest first.
import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { router, Stack } from 'expo-router';
import { useEffect, useRef, useState } from 'react';
import { Animated, Easing, FlatList, Platform, Pressable, RefreshControl, View } from 'react-native';

import { Kpis, countByStatus } from '../components/Kpis';
import { ListingCard } from '../components/ListingCard';
import { Rise } from '../components/Motion';
import { Button, Field, Note, T } from '../components/ui';
import type { Status } from '../lib/api';
import { registerForPush } from '../lib/notifications';
import { saveSetupChoice, segmentSpot, setupChoice } from '../lib/onboarding';
import { useSession } from '../lib/session';
import { easeInOut, fonts, pill, useColors } from '../lib/theme';

const FILTERS: { value: Status | ''; label: string }[] = [
  { value: '', label: 'الكل' },
  { value: 'available', label: 'متاح' },
  { value: 'reserved', label: 'محجوز' },
  { value: 'sold', label: 'مباع' },
];

function useDebounced<T>(value: T, ms: number) {
  const [v, setV] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setV(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return v;
}

export default function Listings() {
  const { api } = useSession();
  const c = useColors();
  const [q, setQ] = useState('');
  const [status, setStatus] = useState<Status | ''>('');
  const query = useDebounced(q, 300);

  const listings = useQuery({
    queryKey: ['listings', query, status],
    queryFn: () => api.listListings({ q: query, status }),
    placeholderData: keepPreviousData,
  });

  // Every row, for the counters. Same key as the unfiltered list, so it is
  // usually already in the cache.
  const all = useQuery({ queryKey: ['listings', '', ''], queryFn: () => api.listListings({ q: '', status: '' }) });

  // A new account (no rows yet) gets the one-time setup: notifications, then
  // "add your first listing". Accounts that already have rows skip it and
  // keep the old behaviour (asked for notifications straight away).
  const setupChecked = useRef(false);
  useEffect(() => {
    if (!all.data || setupChecked.current) return;
    setupChecked.current = true;
    const empty = all.data.length === 0;
    setupChoice().then((done) => {
      if (done) return;
      if (empty) router.push('/start');
      else saveSetupChoice('asked').then(() => registerForPush(api)).catch(() => {});
    });
  }, [all.data, api]);

  return (
    <View style={{ flex: 1, backgroundColor: c.bg }}>
      <Stack.Screen
        options={{
          headerRight: () => (
            <Pressable
              testID="account"
              accessibilityRole="button"
              onPress={() => router.push('/account')}
              hitSlop={12}
              style={{ paddingHorizontal: 8 }}>
              <T style={{ color: c.accent, fontFamily: fonts.medium }}>حسابي</T>
            </Pressable>
          ),
        }}
      />
      <FlatList
        data={listings.data ?? []}
        keyExtractor={(l) => String(l.id)}
        contentContainerStyle={{ padding: 16, gap: 12, paddingBottom: 48 }}
        keyboardShouldPersistTaps="handled"
        refreshControl={
          <RefreshControl refreshing={listings.isRefetching} onRefresh={() => void listings.refetch()} tintColor={c.accent} />
        }
        ListHeaderComponent={
          <View style={{ gap: 12, marginBottom: 4 }}>
            <Button testID="add" label="+ إضافة عرض" onPress={() => router.push('/listings/new')} />
            {all.data ? <Kpis counts={countByStatus(all.data)} /> : null}
            <Field testID="search" placeholder="ابحث في عروضك" value={q} onChangeText={setQ} returnKeyType="search" clearButtonMode="while-editing" />
            <Segmented value={status} onChange={setStatus} />
            {listings.data ? <T style={{ color: c.muted }}>العروض: {listings.data.length}</T> : null}
            {listings.error ? <Note>{(listings.error as Error).message}</Note> : null}
          </View>
        }
        ListEmptyComponent={
          listings.isLoading ? undefined : (
            <View style={{ alignItems: 'center', padding: 40, gap: 6 }}>
              <T style={{ fontFamily: fonts.display, fontSize: 18 }}>{q || status ? 'لا نتائج' : 'لا توجد عروض بعد'}</T>
              <T style={{ color: c.muted, textAlign: 'center' }}>
                {q || status ? 'جرّب كلمة أخرى أو حالة أخرى' : 'أضف أول عرض، أو أرسله إلى بوت تيليجرام أو واتساب'}
              </T>
            </View>
          )
        }
        renderItem={({ item, index }) => (
          <Rise delay={Math.min(index, 8) * 45}>
            <ListingCard listing={item} onPress={() => router.push({ pathname: '/listings/[id]', params: { id: String(item.id) } })} />
          </Rise>
        )}
      />
    </View>
  );
}

// The edge the thumb is measured from: the start edge, which is the right in
// Arabic. The phones are natively RTL and read `start` as the right edge (and
// swap a plain `left` to the right, which was the bug). The web build is RTL
// through the page's dir, but React Native Web reads `start` as the left edge,
// so it gets the physical `right`.
const THUMB_EDGE = Platform.OS === 'web' ? 'right' : 'start';

/**
 * The web's segmented status filter: a capsule track with a sliding thumb.
 * The thumb is placed from the start edge (THUMB_EDGE), never `left`: in RTL
 * the phones swap `left` to the right edge, which put the thumb under the
 * mirrored segment (tap «متاح», thumb under «محجوز»).
 */
function Segmented({ value, onChange }: { value: Status | ''; onChange: (v: Status | '') => void }) {
  const c = useColors();
  const PAD = 4;
  const [width, setWidth] = useState(0);
  const index = Math.max(0, FILTERS.findIndex((f) => f.value === value));
  const pos = useRef(new Animated.Value(index)).current;
  const placed = useRef(false);
  useEffect(() => {
    if (!width) return;
    if (!placed.current) {
      placed.current = true;
      pos.setValue(index);
      return;
    }
    Animated.timing(pos, { toValue: index, duration: 420, easing: Easing.bezier(...easeInOut), useNativeDriver: false }).start();
  }, [index, width, pos]);
  const first = segmentSpot(0, width, FILTERS.length, PAD);
  const last = segmentSpot(FILTERS.length - 1, width, FILTERS.length, PAD);
  return (
    <View
      onLayout={(e) => setWidth(e.nativeEvent.layout.width - 2) /* less the 1px border on each side */}
      style={{ flexDirection: 'row', backgroundColor: c.surface2, borderRadius: pill, padding: PAD, borderWidth: 1, borderColor: c.line }}>
      {width ? (
        <Animated.View
          testID="filter-thumb"
          pointerEvents="none"
          style={{
            position: 'absolute',
            top: PAD,
            bottom: PAD,
            [THUMB_EDGE]: pos.interpolate({ inputRange: [0, FILTERS.length - 1], outputRange: [first.start, last.start] }),
            width: first.width,
            borderRadius: pill,
            backgroundColor: c.surface,
            boxShadow: `0 4px 14px -6px ${c.glow}`,
          }}
        />
      ) : null}
      {FILTERS.map((f) => {
        const key = f.value || 'all';
        const on = f.value === value;
        return (
          <Pressable
            key={key}
            testID={`filter-${key}`}
            accessibilityRole="button"
            accessibilityState={{ selected: on }}
            onPress={() => onChange(f.value)}
            style={{ flex: 1, alignItems: 'center', paddingVertical: 9, borderRadius: pill }}>
            <T style={{ color: on ? c.ink : c.muted, fontFamily: on ? fonts.bold : fonts.body, fontSize: 15 }}>{f.label}</T>
          </Pressable>
        );
      })}
    </View>
  );
}
