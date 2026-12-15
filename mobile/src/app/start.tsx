// One-time setup for a new account, right after the first sign-in:
// 1. why notifications matter, then the system prompt (only if they agree);
// 2. how to add the first listing: paste a broker's message (the AI fills the
//    form), or link the Telegram / WhatsApp bot.
import { router } from 'expo-router';
import { useEffect, useState } from 'react';
import { Linking, Pressable, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import { LiquidBox } from '../components/Liquid';
import { Pop, Rise, RingingBell } from '../components/Motion';
import { Button, Note, T } from '../components/ui';
import { ApiError, type ChannelName, type Channels } from '../lib/api';
import { registerForPush } from '../lib/notifications';
import { saveSetupChoice, type PushChoice } from '../lib/onboarding';
import { useSession } from '../lib/session';
import { fonts, pill, radius, useColors } from '../lib/theme';

export default function Start() {
  const { api } = useSession();
  const c = useColors();
  const insets = useSafeAreaInsets();
  const [step, setStep] = useState<'push' | 'first'>('push');
  const [choice, setChoice] = useState<PushChoice>('later');
  const [busy, setBusy] = useState(false);
  const [channels, setChannels] = useState<Channels | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api.channels().then(setChannels, () => setChannels(null));
  }, [api]);

  const allow = async () => {
    setBusy(true);
    setChoice('asked');
    await registerForPush(api).catch(() => {});
    setBusy(false);
    setStep('first');
  };

  const finish = async (then: () => void) => {
    await saveSetupChoice(choice);
    then();
  };
  const close = () => (router.canGoBack() ? router.back() : router.replace('/'));

  const link = (channel: ChannelName) =>
    finish(async () => {
      try {
        const url = await api.linkChannel(channel);
        close();
        await Linking.openURL(url);
      } catch (e) {
        setError(e instanceof ApiError ? e.message : 'تعذر فتح التطبيق، حاول مرة أخرى');
      }
    });

  const pad = { flex: 1, backgroundColor: c.bg, paddingTop: insets.top + 40, paddingBottom: insets.bottom + 20, paddingHorizontal: 24 } as const;

  if (step === 'push') {
    return (
      <View testID="setup-push" style={[pad, { alignItems: 'center', gap: 16 }]}>
        <Pop>
          <LiquidBox style={{ width: 150, height: 150, borderRadius: 75, alignItems: 'center', justifyContent: 'center' }}>
            <RingingBell>
              <Bell color={c.accentDeep} />
            </RingingBell>
          </LiquidBox>
        </Pop>
        <Rise delay={80}>
          <T accessibilityRole="header" style={{ fontFamily: fonts.display, fontSize: 28, lineHeight: 42, textAlign: 'center' }}>
            لا يفوتك أي عرض
          </T>
        </Rise>
        <Rise delay={140}>
          <T style={{ color: c.muted, textAlign: 'center', lineHeight: 26 }}>
            ننبهك فور وصول عرض جديد من تيليجرام أو واتساب، وتفتحه بلمسة.
          </T>
        </Rise>
        <Rise delay={260} style={{ alignSelf: 'stretch' }}>
          <View style={{ flexDirection: 'row', gap: 10, alignItems: 'center', backgroundColor: c.surface, borderRadius: 22, padding: 12, borderWidth: 1, borderColor: c.line, boxShadow: '0 16px 30px -22px rgba(52,35,122,0.6)' }}>
            <View style={{ width: 36, height: 36, borderRadius: 10, backgroundColor: c.primary, alignItems: 'center', justifyContent: 'center' }}>
              <T style={{ color: c.primaryInk, fontFamily: fonts.display, fontSize: 15 }}>A</T>
            </View>
            <View style={{ flex: 1 }}>
              <View style={{ flexDirection: 'row', justifyContent: 'space-between' }}>
                <T style={{ fontFamily: fonts.bold, fontSize: 13 }}>عرض جديد من واتساب</T>
                <T style={{ color: c.muted, fontSize: 13 }}>الآن</T>
              </View>
              <T style={{ color: c.muted, fontSize: 13 }}>أرض للبيع · الملقا · 2,450,000</T>
            </View>
          </View>
        </Rise>
        <View style={{ flex: 1 }} />
        <View style={{ alignSelf: 'stretch', gap: 6 }}>
          <Button testID="setup-allow" label="فعّل التنبيهات" onPress={() => void allow()} busy={busy} />
          <Pressable testID="setup-later" accessibilityRole="button" onPress={() => setStep('first')} style={{ minHeight: 44, alignItems: 'center', justifyContent: 'center' }}>
            <T style={{ color: c.muted }}>ليس الآن</T>
          </Pressable>
        </View>
      </View>
    );
  }

  return (
    <View testID="setup-first" style={[pad, { gap: 12 }]}>
      <Rise dx={-30} dy={0}>
        <T style={{ color: c.accent, fontFamily: fonts.bold, fontSize: 14 }}>الخطوة الأخيرة</T>
        <T accessibilityRole="header" style={{ fontFamily: fonts.display, fontSize: 28, lineHeight: 42 }}>
          أضف أول عرض
        </T>
        <T style={{ color: c.muted }}>اختر الأسهل لك الآن. كل الطرق تصب في الجدول نفسه.</T>
      </Rise>
      {error ? <Note>{error}</Note> : null}
      <Rise delay={80} dx={-30} dy={0}>
        <Choice
          testID="setup-paste"
          liquid
          color={c.primary}
          glyph="نص"
          title="الصق رسالة الوسيط"
          badge="الأسرع"
          body="الذكاء الاصطناعي يعبّئ الخانات وأنت تراجع."
          onPress={() => void finish(() => router.replace('/listings/new'))}
        />
      </Rise>
      {channels?.telegram.available ? (
        <Rise delay={140} dx={-30} dy={0}>
          <Choice testID="setup-telegram" color="#2a9fd8" glyph="T" title="اربط تيليجرام" body="حوّل العروض لبوت AQRGO وتصل لجدولك." onPress={() => void link('telegram')} />
        </Rise>
      ) : null}
      {channels?.whatsapp.available ? (
        <Rise delay={200} dx={-30} dy={0}>
          <Choice testID="setup-whatsapp" color="#1fae55" glyph="W" title="اربط واتساب" body="أرسل العرض لرقم AQRGO على واتساب." onPress={() => void link('whatsapp')} />
        </Rise>
      ) : null}
      <View style={{ flex: 1 }} />
      <Pressable testID="setup-skip" accessibilityRole="button" onPress={() => void finish(close)} style={{ minHeight: 44, alignItems: 'center', justifyContent: 'center' }}>
        <T style={{ color: c.muted }}>لاحقاً، خذني للجدول</T>
      </Pressable>
    </View>
  );
}

function Choice(p: { testID: string; color: string; glyph: string; title: string; body: string; badge?: string; liquid?: boolean; onPress: () => void }) {
  const c = useColors();
  const inner = (
    <View style={{ flexDirection: 'row', gap: 14, alignItems: 'center', padding: 18 }}>
      <View style={{ width: 48, height: 48, borderRadius: 16, backgroundColor: p.color, alignItems: 'center', justifyContent: 'center' }}>
        <T style={{ color: '#fff', fontFamily: fonts.bold, fontSize: 15 }}>{p.glyph}</T>
      </View>
      <View style={{ flex: 1, gap: 2 }}>
        <View style={{ flexDirection: 'row', alignItems: 'center', gap: 8 }}>
          <T style={{ fontFamily: fonts.bold, fontSize: 17 }}>{p.title}</T>
          {p.badge ? (
            <View style={{ backgroundColor: c.primary, borderRadius: pill, paddingHorizontal: 8 }}>
              <T style={{ color: c.primaryInk, fontSize: 11, fontFamily: fonts.medium }}>{p.badge}</T>
            </View>
          ) : null}
        </View>
        <T style={{ color: c.muted, fontSize: 14 }}>{p.body}</T>
      </View>
    </View>
  );
  return (
    <Pressable testID={p.testID} accessibilityRole="button" onPress={p.onPress} style={({ pressed }) => ({ transform: [{ scale: pressed ? 0.98 : 1 }] })}>
      {p.liquid ? (
        <LiquidBox style={{ borderRadius: radius + 2, borderColor: c.lineStrong }}>{inner}</LiquidBox>
      ) : (
        <View style={{ backgroundColor: c.surface, borderRadius: radius + 2, borderWidth: 1, borderColor: c.line }}>{inner}</View>
      )}
    </Pressable>
  );
}

/** A bell drawn with views (no icon font in the app). */
function Bell({ color }: { color: string }) {
  return (
    <View style={{ alignItems: 'center' }} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <View style={{ width: 8, height: 8, borderRadius: 4, backgroundColor: color, marginBottom: -2 }} />
      <View style={{ width: 44, height: 40, borderTopStartRadius: 22, borderTopEndRadius: 22, borderBottomStartRadius: 4, borderBottomEndRadius: 4, backgroundColor: color }} />
      <View style={{ width: 58, height: 6, borderRadius: 3, backgroundColor: color, marginTop: 2 }} />
      <View style={{ width: 14, height: 8, borderBottomStartRadius: 7, borderBottomEndRadius: 7, backgroundColor: color, marginTop: 3 }} />
    </View>
  );
}
