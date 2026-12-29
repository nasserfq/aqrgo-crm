// Client for the AQRGO JSON API (docs/api.md in the repo root).
// Pure TypeScript with an injectable fetch, so it is unit-tested without a phone.

export type Status = 'available' | 'reserved' | 'sold';

export type User = {
  id: number;
  email: string;
  name: string;
  /** The office (team) they work in and their role there. */
  office?: number;
  role?: 'owner' | 'agent';
};

export type OfficeRole = 'owner' | 'agent';
export type Team = {
  office_id: number;
  office_name: string;
  role: OfficeRole;
  members: { user_id: number; name: string; email: string; role: OfficeRole }[];
  offices: { id: number; name: string; role: OfficeRole }[];
};

export type ChannelName = 'telegram' | 'whatsapp';
export type Channels = Record<ChannelName, { available: boolean; linked: boolean }>;

export type Listing = {
  id: number;
  ref_no: number;
  number: string;
  offer_type: string;
  plan_no: string;
  plot_no: string;
  area: string;
  frontages: string;
  location: string;
  price: string;
  buyer: string;
  seller: string;
  broker: string;
  rooms: string;
  bathrooms: string;
  floors: string;
  units: string;
  income: string;
  details: string;
  listed_on: string;
  status: Status;
  status_label: string;
  date_hijri: string;
  date_gregorian: string;
  source: string;
  /** Who added it, in an office (team). Older servers leave these out. */
  added_by?: number;
  added_by_name?: string;
  /** False for a row another agent added: only they or the office owner edit it. */
  can_edit?: boolean;
  /** When it was last saved; sent back as `seen` with an edit. Older servers leave it out. */
  version?: number;
};

/** What the app sends when creating or editing a row. Missing fields are empty. */
export type ListingInput = Partial<
  Omit<
    Listing,
    'id' | 'ref_no' | 'number' | 'status_label' | 'date_hijri' | 'date_gregorian' | 'source' | 'added_by' | 'added_by_name' | 'can_edit' | 'version'
  >
>;

/** A row the AI read from pasted text, not saved yet. */
export type ListingDraft = Omit<ListingInput, 'listed_on'> & { listed_on?: string | null };

export type Meta = {
  fields: { key: keyof ListingInput; label: string }[];
  offer_types: string[];
  statuses: { value: Status; label: string }[];
};

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
    /** The error answer's whole body (e.g. `current` with a 409). */
    public data?: unknown,
  ) {
    super(message);
    this.name = 'ApiError';
  }
}

const OFFLINE = 'تعذر الاتصال بالخادم، تحقق من الإنترنت';
const UNKNOWN = 'حدث خطأ، حاول مرة أخرى';
const SLOW = 'استغرق الطلب وقتاً طويلاً، حاول مرة أخرى';
const REQUEST_TIMEOUT_MS = 15_000;
/** Reading a pasted lead runs the AI and can take over a minute; the server
 * gives up at 75s (`EXTRACT_TIMEOUT` in crates/app/src/lib.rs), so wait longer. */
export const EXTRACT_TIMEOUT_MS = 90_000;

type Options = {
  baseUrl: string;
  getToken: () => string | null;
  fetch?: (url: string, init: RequestInit) => Promise<Response>;
  /** Called on a 401 for a signed-in call, so the app can go back to sign-in. */
  onUnauthorized?: () => void;
};

type RequestConfig = {
  auth?: boolean;
  clearOn401?: boolean;
  timeoutMs?: number;
};

export function createApi(opts: Options) {
  const base = opts.baseUrl.replace(/\/+$/, '');
  const doFetch = opts.fetch ?? ((url, init) => fetch(url, init));

  async function request<T>(
    method: string,
    path: string,
    body?: unknown,
    cfg: RequestConfig = {},
  ): Promise<T> {
    const useAuth = cfg.auth ?? true;
    const clearOn401 = cfg.clearOn401 ?? useAuth;
    const headers: Record<string, string> = { Accept: 'application/json' };
    const token = useAuth ? opts.getToken() : null;
    if (token) headers.Authorization = `Bearer ${token}`;
    if (body !== undefined) headers['Content-Type'] = 'application/json';

    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
    let timedOut = false;
    const timer = controller
      ? setTimeout(() => {
          timedOut = true;
          controller.abort();
        }, cfg.timeoutMs ?? REQUEST_TIMEOUT_MS)
      : null;
    let res: Response;
    try {
      res = await doFetch(base + path, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        ...(controller ? { signal: controller.signal } : {}),
      });
    } catch {
      // Our own timeout is not a lost connection; say so.
      throw new ApiError(0, timedOut ? SLOW : OFFLINE);
    } finally {
      if (timer) clearTimeout(timer);
    }

    const text = await res.text();
    let data: unknown = undefined;
    let invalidJson = false;
    if (text) {
      try {
        data = JSON.parse(text);
      } catch {
        invalidJson = true;
      }
    }
    if (!res.ok) {
      if (res.status === 401 && token && clearOn401) opts.onUnauthorized?.();
      const message =
        data && typeof data === 'object' && 'error' in data && typeof data.error === 'string'
          ? data.error
          : UNKNOWN;
      throw new ApiError(res.status, message, data);
    }
    if (invalidJson) {
      throw new ApiError(res.status, UNKNOWN);
    }
    return data as T;
  }

  return {
    requestCode: (email: string) =>
      request<void>('POST', '/api/v1/auth/code', { email }, { auth: false }),
    /**
     * Signs in with the emailed code. With `appleIdentityToken` (Apple hid the
     * user's email), it also ties that Apple ID to this account.
     */
    verifyCode: (email: string, code: string, appleIdentityToken?: string) =>
      request<{ token: string; user: User }>(
        'POST',
        '/api/v1/auth/verify',
        {
          email,
          code,
          ...(appleIdentityToken ? { apple_identity_token: appleIdentityToken } : {}),
        },
        { auth: false },
      ),
    logout: () => request<void>('POST', '/api/v1/auth/logout', undefined, { clearOn401: false }),
    me: () => request<User>('GET', '/api/v1/me'),
    /** Which sign-in buttons to show. */
    authOptions: () => request<{ google: boolean }>('GET', '/api/v1/auth/options', undefined, { auth: false }),
    /** Finishes Google sign-in: the one-time code from aqrgo://auth plus the app's verifier. */
    googleSignIn: (code: string, verifier: string) =>
      request<{ token: string; user: User }>('POST', '/api/v1/auth/google', { code, verifier }, { auth: false }),
    appleSignIn: (identityToken: string, name: string) =>
      request<{ token: string; user: User }>(
        'POST',
        '/api/v1/auth/apple',
        {
          identity_token: identityToken,
          name,
        },
        { auth: false },
      ),
    /** Makes Sign in with Apple open the signed-in account (even with a hidden email). */
    linkApple: (identityToken: string) =>
      request<{ linked: boolean }>(
        'POST',
        '/api/v1/auth/apple/link',
        { identity_token: identityToken },
        // A 401 here means Apple's identity JWT failed verification, not that our session expired.
        { clearOn401: false },
      ),
    /** Deletes the account and everything in it. */
    deleteAccount: () => request<void>('DELETE', '/api/v1/me'),

    /** The office this person works in now, its people, and their other offices. */
    team: () => request<Team>('GET', '/api/v1/team'),
    /** Works in another of their offices (the server checks the membership). */
    switchOffice: (id: number) => request<void>('POST', `/api/v1/offices/${id}/switch`),

    /** Which chat bots the server runs, and which this account has linked. */
    channels: () => request<Channels>('GET', '/api/v1/channels'),
    /** A one-time link that opens the bot and ties that chat to this account. */
    linkChannel: async (channel: ChannelName) =>
      (await request<{ url: string }>('POST', `/api/v1/channels/${channel}/link`)).url,
    unlinkChannel: (channel: ChannelName) => request<void>('DELETE', `/api/v1/channels/${channel}`),

    listListings: async (filter: { q?: string; status?: Status | '' }) => {
      const params: string[] = [];
      const q = filter.q?.trim();
      if (q) params.push(`q=${encodeURIComponent(q)}`);
      if (filter.status) params.push(`status=${filter.status}`);
      const query = params.length ? `?${params.join('&')}` : '';
      const r = await request<{ listings: Listing[] }>('GET', `/api/v1/listings${query}`);
      return r.listings;
    },
    meta: () => request<Meta>('GET', '/api/v1/listings/meta'),
    /** Reads a pasted lead with the AI; returns drafts, saves nothing. */
    extractListings: async (text: string) => {
      const r = await request<{ listings: ListingDraft[] }>(
        'POST',
        '/api/v1/listings/extract',
        { text },
        { timeoutMs: EXTRACT_TIMEOUT_MS },
      );
      return r.listings;
    },
    getListing: (id: number) => request<Listing>('GET', `/api/v1/listings/${id}`),
    createListing: (input: ListingInput) => request<Listing>('POST', '/api/v1/listings', input),
    /**
     * Saves an edit. With `seen` (the version the screen opened), the server
     * refuses with a 409 if anyone saved the row since; see `staleCurrent`.
     */
    updateListing: (id: number, input: ListingInput, seen?: number) =>
      request<Listing>('PUT', `/api/v1/listings/${id}`, seen === undefined ? input : { ...input, seen }),
    deleteListing: (id: number) => request<void>('DELETE', `/api/v1/listings/${id}`),

    registerDevice: (token: string, platform: 'ios' | 'android') =>
      request<void>('POST', '/api/v1/push/devices', { token, platform }),
    unregisterDevice: (token: string) => request<void>('DELETE', '/api/v1/push/devices', { token }),
  };
}

export type Api = ReturnType<typeof createApi>;

/** The row as it is now, when a save was refused because someone saved it first (409). */
export function staleCurrent(e: unknown): Listing | null {
  if (!(e instanceof ApiError) || e.status !== 409) return null;
  const d = e.data;
  if (d && typeof d === 'object' && 'current' in d && d.current && typeof d.current === 'object') {
    return d.current as Listing;
  }
  return null;
}
