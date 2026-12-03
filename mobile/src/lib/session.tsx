// Holds the sign-in token in the phone's secure storage (Keychain / Keystore)
// and gives every screen an API client that sends it.
import Constants from 'expo-constants';
import * as storage from './storage';
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';

import { createApi, type Api, type User } from './api';
import { clearPushToken, unregisterFromPush } from './notifications';

const TOKEN_KEY = 'aqrgo.token';
const USER_KEY = 'aqrgo.user';

export const API_URL: string =
  (Constants.expoConfig?.extra?.apiUrl as string | undefined) ?? 'https://aqrgo.com';

type Session = {
  ready: boolean;
  user: User | null;
  api: Api;
  signIn: (token: string, user: User) => Promise<void>;
  signOut: () => Promise<void>;
  /** Drops the saved sign-in without calling the server (the account is gone). */
  forget: () => Promise<void>;
};

const SessionContext = createContext<Session | null>(null);

export function SessionProvider({ children, api: injected }: { children: ReactNode; api?: Api }) {
  const token = useRef<string | null>(null);
  const [user, setUser] = useState<User | null>(null);
  const [ready, setReady] = useState(false);

  const clear = useCallback(async () => {
    token.current = null;
    setUser(null);
    await Promise.all([
      storage.deleteItem(TOKEN_KEY),
      storage.deleteItem(USER_KEY),
      clearPushToken(),
    ]).catch(() => {});
  }, []);

  const api = useMemo(
    () =>
      injected ??
      createApi({
        baseUrl: API_URL,
        getToken: () => token.current,
        onUnauthorized: () => void clear(),
      }),
    [injected, clear],
  );

  useEffect(() => {
    (async () => {
      try {
        const [t, u] = await Promise.all([
          storage.getItem(TOKEN_KEY),
          storage.getItem(USER_KEY),
        ]);
        if (t && u) {
          const parsed = JSON.parse(u) as User;
          if (parsed && typeof parsed.id === 'number' && typeof parsed.email === 'string') {
            token.current = t;
            setUser(parsed);
          } else {
            await clear();
          }
        }
      } catch {
        // Unreadable/corrupted storage: clear stale keys and start signed out.
        await clear();
      } finally {
        setReady(true);
      }
    })();
  }, [clear]);

  const signIn = useCallback(async (t: string, u: User) => {
    try {
      await storage.setItem(TOKEN_KEY, t);
      await storage.setItem(USER_KEY, JSON.stringify(u));
    } catch (e) {
      await Promise.all([
        storage.deleteItem(TOKEN_KEY),
        storage.deleteItem(USER_KEY),
      ]).catch(() => {});
      throw e;
    }
    token.current = t;
    setUser(u);
  }, []);

  const signOut = useCallback(async () => {
    await Promise.allSettled([unregisterFromPush(api), api.logout()]);
    await clear();
  }, [api, clear]);

  const value: Session = useMemo(
    () => ({
      ready,
      user,
      api,
      signIn,
      signOut,
      forget: clear,
    }),
    [ready, user, api, signIn, signOut, clear],
  );

  return <SessionContext.Provider value={value}>{children}</SessionContext.Provider>;
}

export function useSession(): Session {
  const s = useContext(SessionContext);
  if (!s) throw new Error('useSession outside SessionProvider');
  return s;
}
