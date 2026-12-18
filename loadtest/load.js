// AQRGO load test (k6). Ramps up people who browse their table, search it,
// open rows, add a row, and visitors who open the landing page. Fails if more
// than 1% of requests fail or pages get slow. Seed first with seed.ts.
//
//   k6 run -e BASE_URL=http://localhost:8099 -e PEAK=50 load.js
import http from 'k6/http';
import { check, group, sleep } from 'k6';

const BASE = __ENV.BASE_URL || 'http://localhost:8099';
const PEAK = Number(__ENV.PEAK || 50);
const HOLD = __ENV.HOLD || '2m';
const people = JSON.parse(open('./tokens.json'));
const SEARCHES = ['الملقا', 'أرض', 'فيلا', 'على السوم', '3012'];

export const options = {
  scenarios: {
    agents: {
      executor: 'ramping-vus',
      exec: 'agent',
      stages: [
        { duration: '30s', target: PEAK },
        { duration: HOLD, target: PEAK },
        { duration: '15s', target: 0 },
      ],
    },
    // Landing page visitors: one a second for every five people at the peak.
    visitors: {
      executor: 'ramping-arrival-rate',
      exec: 'visitor',
      startRate: 1,
      timeUnit: '1s',
      stages: [
        { duration: '30s', target: Math.max(1, Math.round(PEAK / 5)) },
        { duration: HOLD, target: Math.max(1, Math.round(PEAK / 5)) },
        { duration: '15s', target: 0 },
      ],
      preAllocatedVUs: 20,
      maxVUs: 200,
    },
  },
  thresholds: {
    http_req_failed: ['rate<0.01'],
    checks: ['rate>0.99'],
    'http_req_duration{page:table}': ['p(95)<800'],
    'http_req_duration{page:search}': ['p(95)<500'],
    'http_req_duration{page:api}': ['p(95)<500'],
    'http_req_duration{page:write}': ['p(95)<500'],
    'http_req_duration{page:landing}': ['p(95)<300'],
  },
};

function pick(list) {
  return list[Math.floor(Math.random() * list.length)];
}

export function agent() {
  const me = people[(__VU - 1) % people.length];
  const web = { headers: { cookie: `aqrgo_session=${me.token}` } };
  const api = { headers: { authorization: `Bearer ${me.token}`, 'content-type': 'application/json' } };

  group('table', () => {
    const r = http.get(`${BASE}/`, { ...web, tags: { page: 'table' } });
    check(r, { 'table 200': (x) => x.status === 200 && x.body.includes('جدول العروض') });
  });
  sleep(1 + Math.random() * 2);

  group('search', () => {
    const q = encodeURIComponent(pick(SEARCHES));
    const r = http.get(`${BASE}/rows?q=${q}`, { ...web, tags: { page: 'search' } });
    check(r, { 'search 200': (x) => x.status === 200 });
  });
  sleep(1 + Math.random() * 2);

  group('app', () => {
    const list = http.get(`${BASE}/api/v1/listings`, { ...api, tags: { page: 'api' } });
    check(list, { 'api list 200': (x) => x.status === 200 });
    const one = http.get(`${BASE}/api/v1/listings/${pick(me.ids)}`, { ...api, tags: { page: 'api' } });
    check(one, { 'api row 200': (x) => x.status === 200 });
  });
  sleep(1 + Math.random() * 2);

  // About one visit in five adds a row, like a busy agent would.
  if (Math.random() < 0.2) {
    const body = JSON.stringify({ offer_type: 'أرض للبيع', location: 'الملقا، الرياض', price: 'على السوم' });
    const r = http.post(`${BASE}/api/v1/listings`, body, { ...api, tags: { page: 'write' } });
    check(r, { 'add row 201': (x) => x.status === 201 });
  }
  sleep(1 + Math.random() * 3);
}

export function visitor() {
  const r = http.get(`${BASE}/`, { tags: { page: 'landing' } });
  check(r, { 'landing 200': (x) => x.status === 200 });
}
