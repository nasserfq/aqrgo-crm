// Signs in the load test's people through the real email-code API and gives
// each one a full table, then writes their tokens to tokens.json for k6.
// Needs the app running with its log in SERVER_LOG (codes are logged when AWS
// is not configured). Run from this folder: `node seed.ts` (Node 22.18+).
import fs from 'node:fs';

const BASE = process.env.BASE_URL ?? 'http://localhost:8099';
const LOG = process.env.SERVER_LOG ?? 'server.log';
const PEOPLE = Number(process.env.PEOPLE ?? 5);
const ROWS = Number(process.env.ROWS_PER_PERSON ?? 300);

const AREAS = ['الملقا', 'النرجس', 'العارض', 'الياسمين', 'حطين', 'القيروان', 'الصحافة', 'الربيع'];
const TYPES = ['أرض للبيع', 'فيلا للبيع', 'شقة للإيجار', 'عمارة للبيع', 'دور للإيجار'];

async function post(path: string, body: unknown, token?: string): Promise<Response> {
  const res = await fetch(BASE + path, {
    method: 'POST',
    headers: {
      'content-type': 'application/json',
      ...(token ? { authorization: `Bearer ${token}` } : {}),
    },
    body: JSON.stringify(body),
  });
  if (res.status >= 400) throw new Error(`${path}: ${res.status} ${await res.text()}`);
  return res;
}

async function codeFor(email: string): Promise<string> {
  for (let i = 0; i < 50; i++) {
    const text = fs.readFileSync(LOG, 'utf8');
    const at = text.lastIndexOf(email);
    const m = at >= 0 ? text.slice(at).match(/sign-in code is (\d{6})/) : null;
    if (m) return m[1];
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`no sign-in code logged for ${email}`);
}

async function signIn(email: string): Promise<string> {
  await post('/api/v1/auth/code', { email });
  const res = await post('/api/v1/auth/verify', { email, code: await codeFor(email) });
  const body = (await res.json()) as { token: string };
  return body.token;
}

function row(i: number): Record<string, string> {
  return {
    offer_type: TYPES[i % TYPES.length],
    location: `${AREAS[i % AREAS.length]}، الرياض`,
    plan_no: String(3000 + (i % 400)),
    plot_no: String(i + 1),
    area: `${400 + ((i * 37) % 900)} م²`,
    price: i % 3 === 0 ? 'على السوم' : `${(i % 9) + 1},${(i * 13) % 1000} ريال`,
    details: 'عرض تجريبي لاختبار الحمل',
  };
}

const people: { token: string; ids: number[] }[] = [];
for (let p = 0; p < PEOPLE; p++) {
  const token = await signIn(`load-${p}-${Date.now()}@example.com`);
  const ids: number[] = [];
  for (let i = 0; i < ROWS; i++) {
    const res = await post('/api/v1/listings', row(i), token);
    ids.push(((await res.json()) as { id: number }).id);
  }
  people.push({ token, ids });
  console.log(`person ${p + 1}/${PEOPLE}: ${ids.length} rows`);
}
fs.writeFileSync('tokens.json', JSON.stringify(people));
