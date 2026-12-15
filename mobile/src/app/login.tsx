// Sign in: Google, Apple (on iPhone), or email then the 6-digit code from the
// email (same as the web).
import { useEffect, useRef, useState } from 'react';
import * as AppleAuthentication from 'expo-apple-authentication';
import { Image, KeyboardAvoidingView, Platform, ScrollView, useColorScheme, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import { Button, Field, Note, T } from '../components/ui';
import { ApiError } from '../lib/api';
import { API_URL, useSession } from '../lib/session';
import {
  appleAvailable,
  isHiddenAppleEmail,
  signInWithApple,
  signInWithGoogle,
  type AppleSignedIn,
  type SignedIn,
} from '../lib/social';
import { fonts, useColors } from '../lib/theme';
import { LiquidBox } from '../components/Liquid';
import { Intro } from '../components/Intro';
import { introSeen, markIntroSeen } from '../lib/onboarding';

export default function Login() {
  const { api, signIn } = useSession();
  const c = useColors();
  const scheme = useColorScheme();
  const insets = useSafeAreaInsets();
  const [step, setStep] = useState<'email' | 'code'>('email');
  // Set after Sign in with Apple when Apple hid the email: we ask for the real
  // one once, so Apple, Google and the email code all open the same account.
  const [hiddenApple, setHiddenApple] = useState<NonNullable<AppleSignedIn> | null>(null);
  const [email, setEmail] = useState('');
  const [code, setCode] = useState('');
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const [google, setGoogle] = useState(false);
  const [apple, setApple] = useState(false);

  // First open on this phone: the intro, then sign-in.
  const [intro, setIntro] = useState<boolean | null>(null);
  useEffect(() => {
    let live = true;
    introSeen().then((seen) => live && setIntro(!seen));
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => {
    api.authOptions().then((o) => setGoogle(o.google), () => setGoogle(false));
    if (Platform.OS === 'ios') appleAvailable().then(setApple);
  }, [api]);

  const run = async (fn: () => Promise<void>) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(e instanceof ApiError ? e.message : 'حدث خطأ، حاول مرة أخرى');
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const sendCode = () => {
    if (!email.trim()) return;
    return run(async () => {
      await api.requestCode(email.trim());
      setCode('');
      setStep('code');
    });
  };

  const withProvider = (start: () => Promise<SignedIn>) =>
    run(async () => {
      const signed = await start();
      if (signed) await signIn(signed.token, signed.user);
    });

  const withApple = () =>
    run(async () => {
      const signed = await signInWithApple(api);
      if (!signed) return;
      if (isHiddenAppleEmail(signed.user.email)) {
        setHiddenApple(signed);
        setStep('email');
      } else {
        await signIn(signed.token, signed.user);
      }
    });

  const verify = () => {
    const cleanCode = code.trim();
    if (cleanCode.length < 6) return;
    return run(async () => {
      const { token, user } = await api.verifyCode(email.trim(), cleanCode, hiddenApple?.identityToken);
      await signIn(token, user);
    });
  };

  if (intro === null) return <View style={{ flex: 1, backgroundColor: c.bg }} />;
  if (intro) {
    return (
      <Intro
        onDone={() => {
          setIntro(false);
          void markIntroSeen();
        }}
      />
    );
  }

  return (
    <KeyboardAvoidingView style={{ flex: 1, backgroundColor: c.bg }} behavior={Platform.OS === 'ios' ? 'padding' : undefined}>
      <ScrollView
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={{ padding: 24, paddingTop: insets.top + 48, gap: 20, flexGrow: 1 }}>
        <Image source={require('../../assets/logo.png')} style={{ width: 211, height: 58 }} resizeMode="contain" accessibilityLabel="AQRGO" />
        <LiquidBox style={{ padding: 22 }}>
          <T style={{ fontFamily: fonts.display, fontSize: 30, lineHeight: 46 }}>
            الصق العرض.{'\n'}
            <T style={{ fontFamily: fonts.display, fontSize: 30, color: c.accent }}>والجدول يرتب نفسه.</T>
          </T>
        </LiquidBox>
        <T style={{ color: c.muted }}>جدول العروض العقارية، يُعبأ من التطبيق أو الموقع أو من تيليجرام</T>

        {error ? <Note>{error}</Note> : null}

        {step === 'email' && hiddenApple ? (
          <View style={{ gap: 16 }}>
            <Note kind="info">
              أخفت Apple بريدك عنّا. اكتب بريدك مرة واحدة ليفتح الدخول عبر Apple حسابك نفسه الذي تدخله بـ Google أو برمز البريد.
            </Note>
            <Field
              testID="join-email"
              label="بريدك الإلكتروني"
              placeholder="name@example.com"
              value={email}
              onChangeText={setEmail}
              autoCapitalize="none"
              autoComplete="email"
              keyboardType="email-address"
              textContentType="emailAddress"
              returnKeyType="send"
              onSubmitEditing={sendCode}
              style={{ writingDirection: 'ltr', textAlign: 'right' }}
            />
            <Button testID="join-send-code" label="أرسل رمز التأكيد" onPress={sendCode} busy={busy} disabled={!email.trim()} />
            <Button
              testID="join-skip"
              kind="outline"
              label="متابعة ببريد Apple المخفي (حساب مستقل)"
              onPress={() => run(() => signIn(hiddenApple.token, hiddenApple.user))}
              disabled={busy}
            />
            <Button
              testID="join-cancel"
              kind="outline"
              label="رجوع لخيارات الدخول"
              onPress={() => {
                setHiddenApple(null);
                setError(null);
              }}
              disabled={busy}
            />
          </View>
        ) : step === 'email' ? (
          <View style={{ gap: 16 }}>
            {apple ? (
              <View pointerEvents={busy ? 'none' : 'auto'} style={{ opacity: busy ? 0.55 : 1 }}>
                <AppleAuthentication.AppleAuthenticationButton
                  testID="apple"
                  buttonType={AppleAuthentication.AppleAuthenticationButtonType.SIGN_IN}
                  buttonStyle={
                    scheme === 'dark'
                      ? AppleAuthentication.AppleAuthenticationButtonStyle.WHITE
                      : AppleAuthentication.AppleAuthenticationButtonStyle.BLACK
                  }
                  cornerRadius={26}
                  style={{ height: 52 }}
                  onPress={withApple}
                />
              </View>
            ) : null}
            {google ? (
              <Button
                testID="google"
                kind="outline"
                label="الدخول بحساب Google"
                onPress={() => withProvider(() => signInWithGoogle(api, API_URL))}
                disabled={busy}
              />
            ) : null}
            {apple || google ? <T style={{ color: c.muted, textAlign: 'center' }}>أو برمز على بريدك</T> : null}
            <Field
              testID="email"
              label="البريد الإلكتروني"
              placeholder="name@example.com"
              value={email}
              onChangeText={setEmail}
              autoCapitalize="none"
              autoComplete="email"
              keyboardType="email-address"
              textContentType="emailAddress"
              returnKeyType="send"
              onSubmitEditing={sendCode}
              style={{ writingDirection: 'ltr', textAlign: 'right' }}
            />
            <Button testID="send-code" label="أرسل رمز الدخول" onPress={sendCode} busy={busy} disabled={!email.trim()} />
          </View>
        ) : (
          <View style={{ gap: 16 }}>
            <Note kind="info">أرسلنا رمزاً من ٦ أرقام إلى {email.trim()}</Note>
            <Field
              testID="code"
              label="رمز الدخول"
              placeholder="••••••"
              value={code}
              onChangeText={setCode}
              keyboardType="number-pad"
              textContentType="oneTimeCode"
              autoComplete="one-time-code"
              // Real codes are 6 digits; App Review's demo account uses a longer one.
              maxLength={16}
              autoFocus
              onSubmitEditing={verify}
              style={{
                fontSize: 26,
                letterSpacing: code.length > 6 ? 2 : 10,
                textAlign: 'center',
                writingDirection: 'ltr',
                fontFamily: fonts.display,
              }}
            />
            <Button testID="verify" label="دخول" onPress={verify} busy={busy} disabled={code.trim().length < 6} />
            <Button
              label="تغيير البريد"
              kind="outline"
              disabled={busy}
              onPress={() => {
                setStep('email');
                setError(null);
              }}
            />
          </View>
        )}
      </ScrollView>
    </KeyboardAvoidingView>
  );
}
