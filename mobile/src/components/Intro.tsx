// The first-run intro, before sign-in: the logo builds itself out of its
// squares, then three slides show what AQRGO does, each with a small live
// illustration (paste and the AI fills a row; the bot answers and a
// notification drops in; the counters count up). Swipe or tap «التالي»;
// «تخطي» goes straight to sign-in. Shown once per phone.
import { useEffect, useRef, useState } from 'react';
import { Animated, Easing, Image, PanResponder, Pressable, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import { useTicker } from '../lib/onboarding';
import { fonts, pill, radius, useColors } from '../lib/theme';
import { LiquidBox, useReducedMotion } from './Liquid';
import { PageDot, Pop, Rise, TypingDots } from './Motion';
import { Button, T } from './ui';

const SLIDES = 3;

export function Intro({ onDone }: { onDone: () => void }) {
  const c = useColors();
  const insets = useSafeAreaInsets();
  const reduced = useReducedMotion();
  const [splash, setSplash] = useState(!reduced);
  const [page, setPage] = useState(0);

  useEffect(() => {
    if (!splash) return;
    const id = setTimeout(() => setSplash(false), 1700);
    return () => clearTimeout(id);
  }, [splash]);

  const next = () => (page < SLIDES - 1 ? setPage(page + 1) : onDone());
  const prev = () => page > 0 && setPage(page - 1);

  // Arabic reads right to left, so the next page comes in from the left:
  // swipe left-to-right for the next one.
  const nav = useRef({ next, prev });
  nav.current = { next, prev };
  const swipe = useRef(
    PanResponder.create({
      onMoveShouldSetPanResponder: (_, g) => Math.abs(g.dx) > 14 && Math.abs(g.dx) > Math.abs(g.dy),
      onPanResponderRelease: (_, g) => {
        if (g.dx > 50) nav.current.next();
        else if (g.dx < -50) nav.current.prev();
      },
    }),
  ).current;

  if (splash) return <Splash />;

  return (
    <View testID="intro" style={{ flex: 1, backgroundColor: c.bg, paddingTop: insets.top + 8, paddingBottom: insets.bottom + 16, paddingHorizontal: 22 }}>
      <View style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', minHeight: 44 }}>
        <Image source={require('../../assets/logo.png')} style={{ width: 102, height: 28 }} resizeMode="contain" accessibilityLabel="AQRGO" />
        <Pressable testID="intro-skip" accessibilityRole="button" onPress={onDone} hitSlop={12} style={{ minHeight: 44, justifyContent: 'center', paddingHorizontal: 6 }}>
          <T style={{ color: c.muted }}>تخطي</T>
        </Pressable>
      </View>

      <View style={{ flex: 1 }} {...swipe.panHandlers}>
        <Rise key={page} dx={-36} dy={0} duration={520} style={{ flex: 1, gap: 14, paddingTop: 10 }}>
          <LiquidBox style={{ minHeight: 330, flexGrow: 1, maxHeight: 420, padding: 16, borderRadius: 28 }}>
            {page === 0 ? <PasteArt /> : page === 1 ? <BotArt /> : <CountersArt />}
          </LiquidBox>
          <T accessibilityRole="header" style={{ fontFamily: fonts.display, fontSize: 27, lineHeight: 42, marginTop: 6 }}>
            {HEAD[page][0]} <T style={{ fontFamily: fonts.display, fontSize: 27, color: c.accent }}>{HEAD[page][1]}</T>
          </T>
          <T style={{ color: c.muted, lineHeight: 26 }}>{HEAD[page][2]}</T>
        </Rise>
      </View>

      <View style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 12, paddingTop: 12 }}>
        <View style={{ flexDirection: 'row', gap: 6 }} accessibilityLabel={`الصفحة ${page + 1} من ${SLIDES}`}>
          {Array.from({ length: SLIDES }, (_, i) => (
            <PageDot key={i} on={i === page} />
          ))}
        </View>
        <View style={{ minWidth: 150 }}>
          <Button testID="intro-next" label={page === SLIDES - 1 ? 'ابدأ الآن' : 'التالي'} onPress={next} />
        </View>
      </View>
    </View>
  );
}

const HEAD: [string, string, string][] = [
  ['الصق العرض.', 'والجدول يرتب نفسه.', 'انسخ رسالة الوسيط كما هي، ونحوّلها إلى صف مرتّب: النوع، الموقع، المخطط، القطعة، المساحة والسعر.'],
  ['أرسله للبوت.', 'ويصلك في الجدول.', 'حوّل العروض من تيليجرام أو واتساب إلى بوت AQRGO، وتنبيه على جوالك مع كل عرض جديد.'],
  ['كل عرض بحالته.', 'بلمسة واحدة.', 'متاح، محجوز أو مباع. ابحث وفلتر، وجدولك نفسه على الجوال والموقع والكمبيوتر.'],
];

/** The logo's little house of squares, built bottom row first, then the name. */
function Splash() {
  const c = useColors();
  const rows = [[2], [1, 2, 3], [0, 1, 2, 3, 4], [0, 1, 3, 4], [0, 1, 3, 4]];
  const shades = ['#c3b1f6', '#a993f0', '#8a6fe6', '#6c4fd8', '#4b36a8'];
  return (
    <View testID="intro-splash" style={{ flex: 1, backgroundColor: c.bg, alignItems: 'center', justifyContent: 'center', gap: 22 }}>
      <View style={{ width: 130, height: 130, direction: 'ltr' }} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
        {rows.flatMap((xs, y) =>
          xs.map((x, i) => (
            <Rise
              key={`${x}-${y}`}
              dy={-60}
              delay={(4 - y) * 110 + i * 40}
              duration={650}
              style={{ position: 'absolute', left: 2 + x * 26, top: 2 + y * 26, width: 24, height: 24, borderRadius: 5, backgroundColor: shades[y] }}
            />
          )),
        )}
      </View>
      <Rise delay={850}>
        <T style={{ fontFamily: fonts.display, fontSize: 40, lineHeight: 52, letterSpacing: 1, writingDirection: 'ltr' }}>AQRGO</T>
      </Rise>
      <Rise delay={1050}>
        <T style={{ color: c.muted }}>جدول عروضك العقارية، يرتّب نفسه</T>
      </Rise>
    </View>
  );
}

const MESSAGE = 'للبيع أرض في حي الملقا، مخطط 2456 قطعة 12، المساحة 625م، السعر 2,450,000 ريال';
const FIELDS: [string, string][] = [
  ['النوع', 'أرض للبيع'],
  ['الموقع', 'الملقا'],
  ['المخطط', '2456'],
  ['القطعة', '12'],
  ['المساحة', '625'],
  ['السعر', '2,450,000'],
];

/** Slide 1: the broker's message types itself, the AI reads it, the fields drop into a row. */
function PasteArt() {
  const c = useColors();
  const t = useTicker(true, 40);
  const typed = MESSAGE.slice(0, Math.min(MESSAGE.length, t * 7));
  const reading = t * 7 >= MESSAGE.length && t >= 13 && t < 22;
  const filled = t >= 22 ? Math.min(FIELDS.length, Math.floor((t - 22) / 2) + 1) : 0;
  return (
    <View style={{ gap: 12 }}>
      <View style={{ alignSelf: 'flex-start', maxWidth: '92%', backgroundColor: c.surface, borderRadius: 18, borderBottomStartRadius: 6, padding: 12, minHeight: 96, overflow: 'hidden' }}>
        <T style={{ fontSize: 12, color: c.muted }}>رسالة الوسيط</T>
        <T style={{ fontSize: 14, lineHeight: 24 }}>{typed}</T>
        {reading ? <ScanLine /> : null}
      </View>
      <View style={{ minHeight: 22 }}>
        {reading ? (
          <Pop>
            <T style={{ fontSize: 13, color: c.accentDeep, fontFamily: fonts.medium }}>الذكاء الاصطناعي يقرأ العرض…</T>
          </Pop>
        ) : filled ? (
          <Pop>
            <T style={{ fontSize: 13, color: c.mint, fontFamily: fonts.medium }}>✓ صار صفاً في جدولك</T>
          </Pop>
        ) : null}
      </View>
      <View style={{ backgroundColor: c.surface, borderRadius: 20, padding: 14, flexDirection: 'row', flexWrap: 'wrap', rowGap: 10, borderWidth: 1, borderColor: c.line }}>
        {FIELDS.map(([label, value], i) => (
          <View key={label} style={{ width: '33.33%', minHeight: 44, gap: 2 }}>
            <T style={{ fontSize: 11, color: c.muted }}>{label}</T>
            {i < filled ? (
              <Pop>
                <T style={{ fontFamily: fonts.bold, fontSize: 14 }}>{value}</T>
              </Pop>
            ) : (
              <View style={{ height: 14, width: '80%', borderRadius: 6, backgroundColor: c.accentSoft, marginTop: 4 }} />
            )}
          </View>
        ))}
      </View>
    </View>
  );
}

/** A glowing line that sweeps up and down over the message while the AI reads it. */
function ScanLine() {
  const c = useColors();
  const v = useRef(new Animated.Value(0)).current;
  useEffect(() => {
    const a = Animated.loop(
      Animated.sequence([
        Animated.timing(v, { toValue: 1, duration: 900, easing: Easing.inOut(Easing.quad), useNativeDriver: true }),
        Animated.timing(v, { toValue: 0, duration: 900, easing: Easing.inOut(Easing.quad), useNativeDriver: true }),
      ]),
    );
    a.start();
    return () => a.stop();
  }, [v]);
  return (
    <Animated.View
      pointerEvents="none"
      style={{
        position: 'absolute',
        start: 0,
        end: 0,
        top: 8,
        height: 3,
        borderRadius: 3,
        backgroundColor: c.accent,
        boxShadow: `0 0 14px 3px ${c.glow}`,
        transform: [{ translateY: v.interpolate({ inputRange: [0, 1], outputRange: [0, 80] }) }],
      }}
    />
  );
}

/** Slide 2: a listing goes to the bot, the bot answers, a notification drops in. */
function BotArt() {
  const c = useColors();
  const t = useTicker(true, 24);
  return (
    <View style={{ flex: 1, gap: 10 }}>
      <View style={{ flexDirection: 'row', gap: 8 }}>
        <Channel color="#2a9fd8" label="تيليجرام" />
        <Channel color="#1fae55" label="واتساب" />
      </View>
      <View style={{ flex: 1, minHeight: 180, backgroundColor: c.surface, borderRadius: 20, padding: 12, gap: 8, borderWidth: 1, borderColor: c.line }}>
        <View style={{ flexDirection: 'row', alignItems: 'center', gap: 8, paddingBottom: 8, borderBottomWidth: 1, borderColor: c.accentSoft }}>
          <Avatar size={30} />
          <View>
            <T style={{ fontFamily: fonts.bold, fontSize: 14 }}>بوت AQRGO</T>
            <T style={{ fontSize: 11, color: c.muted, writingDirection: 'ltr' }}>@aqrgo_crm_bot</T>
          </View>
        </View>
        {t >= 3 ? (
          <Pop style={{ alignSelf: 'flex-start', maxWidth: '88%', backgroundColor: c.primary, borderRadius: 16, borderBottomStartRadius: 6, paddingHorizontal: 12, paddingVertical: 8 }}>
            <T style={{ color: c.primaryInk, fontSize: 13 }}>فيلا للبيع في النرجس، مخطط 3210 قطعة 7، 400م، 1,900,000</T>
          </Pop>
        ) : null}
        {t >= 7 && t < 14 ? (
          <View style={{ alignSelf: 'flex-end', backgroundColor: c.accentSoft, borderRadius: 16, paddingHorizontal: 14, paddingVertical: 6 }}>
            <TypingDots />
          </View>
        ) : null}
        {t >= 14 ? (
          <Pop style={{ alignSelf: 'flex-end', maxWidth: '88%', backgroundColor: c.accentSoft, borderRadius: 16, borderBottomEndRadius: 6, paddingHorizontal: 12, paddingVertical: 8 }}>
            <T style={{ fontSize: 13 }}>أضفت العرض رقم 2 إلى جدولك: فيلا للبيع، النرجس.</T>
          </Pop>
        ) : null}
      </View>
      {t >= 20 ? (
        <Rise dy={-30} duration={520} style={{ flexDirection: 'row', gap: 10, alignItems: 'center', backgroundColor: c.surface, borderRadius: 20, padding: 10, boxShadow: '0 16px 30px -18px rgba(52,35,122,0.6)' }}>
          <Avatar size={34} square />
          <View style={{ flex: 1 }}>
            <T style={{ fontFamily: fonts.bold, fontSize: 13 }}>عرض جديد من تيليجرام</T>
            <T style={{ color: c.muted, fontSize: 13 }}>فيلا للبيع · النرجس · 1,900,000</T>
          </View>
        </Rise>
      ) : null}
    </View>
  );
}

function Channel({ color, label }: { color: string; label: string }) {
  const c = useColors();
  return (
    <View style={{ flex: 1, flexDirection: 'row', alignItems: 'center', gap: 8, backgroundColor: c.surface, borderRadius: pill, paddingHorizontal: 10, paddingVertical: 6 }}>
      <View style={{ width: 22, height: 22, borderRadius: 11, backgroundColor: color }} />
      <T style={{ fontSize: 13, fontFamily: fonts.medium }}>{label}</T>
    </View>
  );
}

function Avatar({ size, square }: { size: number; square?: boolean }) {
  const c = useColors();
  return (
    <View style={{ width: size, height: size, borderRadius: square ? 10 : size / 2, backgroundColor: c.primary, alignItems: 'center', justifyContent: 'center' }}>
      <T style={{ color: c.primaryInk, fontFamily: fonts.display, fontSize: size * 0.42 }}>A</T>
    </View>
  );
}

/** Slide 3: the four counters count up and their bars grow. */
function CountersArt() {
  const c = useColors();
  const t = useTicker(true, 14);
  const k = (n: number) => Math.min(n, Math.round((t / 14) * n));
  const tiles: [string, number, string][] = [
    ['كل العروض', 12, c.accent],
    ['متاح', 7, c.mint],
    ['محجوز', 3, c.accent],
    ['مباع', 2, c.sold],
  ];
  return (
    <View style={{ gap: 10 }}>
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: 10 }}>
        {tiles.map(([label, n, color]) => (
          <View key={label} style={{ flexGrow: 1, flexBasis: '45%', backgroundColor: c.surface, borderRadius: radius, padding: 12, borderWidth: 1, borderColor: c.line, gap: 2 }}>
            <View style={{ flexDirection: 'row', alignItems: 'center', gap: 6 }}>
              <View style={{ width: 7, height: 7, borderRadius: 7, backgroundColor: color }} />
              <T style={{ color: c.muted, fontSize: 12 }}>{label}</T>
            </View>
            <T style={{ fontFamily: fonts.display, fontSize: 28, lineHeight: 38 }}>{k(n)}</T>
            <View style={{ height: 4, borderRadius: 4, backgroundColor: c.line, overflow: 'hidden' }}>
              <View style={{ height: 4, borderRadius: 4, backgroundColor: color, width: `${(k(n) / 12) * 100}%` }} />
            </View>
          </View>
        ))}
      </View>
      <View style={{ flexDirection: 'row', gap: 8, flexWrap: 'wrap' }}>
        {(
          [
            ['متاح', c.mintSoft, c.mint],
            ['محجوز', c.accentSoft, c.accentDeep],
            ['مباع', c.soldSoft, c.sold],
          ] as const
        ).map(([label, bg, fg], i) => (
          <Pop key={label} delay={300 + i * 180} style={{ flexDirection: 'row', alignItems: 'center', gap: 6, backgroundColor: bg, paddingHorizontal: 12, paddingVertical: 3, borderRadius: pill }}>
            <View style={{ width: 6, height: 6, borderRadius: 6, backgroundColor: fg }} />
            <T style={{ color: fg, fontSize: 13, fontFamily: fonts.medium }}>{label}</T>
          </Pop>
        ))}
      </View>
    </View>
  );
}
