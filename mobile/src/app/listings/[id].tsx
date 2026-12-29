import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { router, useLocalSearchParams } from 'expo-router';
import { useState } from 'react';
import { ActivityIndicator, Alert, View } from 'react-native';

import { ListingForm, toInput } from '../../components/ListingForm';
import { Note } from '../../components/ui';
import { staleCurrent, type ListingInput } from '../../lib/api';
import { useSession } from '../../lib/session';
import { useColors } from '../../lib/theme';

export default function EditListing() {
  const { id } = useLocalSearchParams<{ id: string }>();
  const listingId = Number(id);
  const validId = Number.isInteger(listingId) && listingId > 0;
  const { api, user } = useSession();
  const c = useColors();
  const qc = useQueryClient();

  const goBack = () => {
    if (router.canGoBack()) router.back();
    else router.replace('/');
  };

  const done = async () => {
    goBack();
    await qc.invalidateQueries({ queryKey: ['listings'] });
    qc.removeQueries({ queryKey: ['listing', listingId] });
  };
  // The version this screen is editing. A save refused because someone saved
  // the row first moves it on to theirs, so pressing Save again means "mine wins".
  const [seen, setSeen] = useState<number | undefined>(undefined);
  const save = useMutation({
    mutationFn: (input: ListingInput) => api.updateListing(listingId, input, seen ?? listing.data?.version),
    onSuccess: done,
    onError: (e) => {
      const now = staleCurrent(e);
      if (now?.version !== undefined) setSeen(now.version);
    },
  });
  const remove = useMutation({ mutationFn: () => api.deleteListing(listingId), onSuccess: done });

  const listing = useQuery({
    queryKey: ['listing', listingId],
    queryFn: () => api.getListing(listingId),
    enabled: validId && !remove.isSuccess,
  });

  if (!validId) {
    return (
      <View style={{ padding: 16 }}>
        <Note>السجل غير موجود</Note>
      </View>
    );
  }
  if (listing.error) {
    return (
      <View style={{ padding: 16 }}>
        <Note>{listing.error.message}</Note>
      </View>
    );
  }
  if (!listing.data) return <ActivityIndicator style={{ marginTop: 48 }} color={c.accent} />;

  const l = listing.data;
  const editable = l.can_edit !== false;
  const addedBy =
    l.added_by_name && user && l.added_by !== user.id ? (
      <Note kind="info">{editable ? `أضافه ${l.added_by_name}` : `أضافه ${l.added_by_name}، ويعدّله هو أو مالك المكتب.`}</Note>
    ) : null;
  if (!editable) {
    return <ListingForm key={l.id} initial={toInput(l)} dateHint={`${l.date_hijri} · ${l.date_gregorian}`} header={addedBy} />;
  }
  return (
    <ListingForm
      key={l.id}
      initial={toInput(l)}
      header={addedBy}
      dateHint={`${l.date_hijri} · ${l.date_gregorian}`}
      busy={save.isPending || remove.isPending}
      error={(save.error ?? remove.error)?.message}
      onSave={(input) => {
        if (!save.isPending && !remove.isPending) save.mutate(input);
      }}
      onDelete={() =>
        Alert.alert('حذف هذا العرض نهائياً؟', 'يُحذف من جدولك ومن موقعك.', [
          { text: 'إلغاء', style: 'cancel' },
          {
            text: 'حذف',
            style: 'destructive',
            onPress: () => {
              if (!remove.isPending) remove.mutate();
            },
          },
        ])
      }
    />
  );
}
