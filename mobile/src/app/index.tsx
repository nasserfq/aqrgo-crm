// The table: search, status filter, one card per row, newest first.
import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { router, Stack } from 'expo-router';
import { useEffect, useRef, useState } from 'react';
import { Animated, Easing, FlatList, Pressable, RefreshControl, View } from 'react-native';

import { Kpis, countByStatus } from '../components/Kpis';
import { ListingCard } from '../components/ListingCard';
import { Button, Field, Note, T } from '../components/ui';
import type { Status } from '../lib/api';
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
        renderItem={({ item }) => (
          <ListingCard listing={item} onPress={() => router.push({ pathname: '/listings/[id]', params: { id: String(item.id) } })} />
        )}
      />
    </View>
  );
}

/** The web's segmented status filter: a capsule track with a sliding thumb. */
function Segmented({ value, onChange }: { value: Status | ''; onChange: (v: Status | '') => void }) {
  const c = useColors();
  const spots = useRef<Record<string, { x: number; width: number }>>({});
  const x = useRef(new Animated.Value(0)).current;
  const w = useRef(new Animated.Value(0)).current;
  const [ready, setReady] = useState(false);
  const slide = (key: string, animate: boolean) => {
    const s = spots.current[key];
    if (!s) return;
    if (!animate) {
      x.setValue(s.x);
      w.setValue(s.width);
      setReady(true);
      return;
    }
    const ease = Easing.bezier(...easeInOut);
    Animated.parallel([
      Animated.timing(x, { toValue: s.x, duration: 420, easing: ease, useNativeDriver: false }),
      Animated.timing(w, { toValue: s.width, duration: 420, easing: ease, useNativeDriver: false }),
    ]).start();
  };
  useEffect(() => slide(value || 'all', true), [value]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <View style={{ flexDirection: 'row', backgroundColor: c.surface2, borderRadius: pill, padding: 4, borderWidth: 1, borderColor: c.line }}>
      {ready ? (
        <Animated.View
          pointerEvents="none"
          style={{
            position: 'absolute',
            top: 4,
            bottom: 4,
            left: x,
            width: w,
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
            onLayout={(e) => {
              spots.current[key] = { x: e.nativeEvent.layout.x, width: e.nativeEvent.layout.width };
              if (on) slide(key, false);
            }}
            style={{ flex: 1, alignItems: 'center', paddingVertical: 9, borderRadius: pill }}>
            <T style={{ color: on ? c.ink : c.muted, fontFamily: on ? fonts.bold : fonts.body, fontSize: 15 }}>{f.label}</T>
          </Pressable>
        );
      })}
    </View>
  );
}
