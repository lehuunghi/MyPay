'use strict';
// Needs MYPAY_BINARY, or the program in bin/.
const assert = require('node:assert/strict');
const { after, afterEach, test } = require('node:test');
const { createMypay } = require('./index.js');

const gateway = {
  name: 'tp_1',
  type: 'TPBANK',
  login_id: 'user',
  password: 'pass',
  device_id: 'device',
  account: '123456789',
};
let running = [];
const start = async (options) => {
  const mypay = await createMypay({ gateways: [], simulator: true, ...options });
  running.push(mypay);
  return mypay;
};
afterEach(async () => {
  await Promise.all(running.map((mypay) => mypay.stop()));
  running = [];
});

test('matches a simulated transfer and reports it once', async () => {
  const seen = [];
  const mypay = await start({ onPayment: (payment) => seen.push(payment) });
  const [target] = await mypay.getTargets();
  assert.equal(target.gatewayName, 'test_bank');
  const request = await mypay.createPaymentRequest({ amount: 50000, gatewayName: 'test_bank' });
  assert.equal(request.status, 'pending');
  assert.match(request.qrUrl, /^data:image/);
  assert.ok(request.expiresAt instanceof Date);

  const content = `CK ${request.description} xuống\u2028dòng "đ"`;
  await mypay.simulatePayment({ amount: 50000, content });
  const paid = await mypay.verifyPaymentRequest(request.id);
  assert.equal(paid.status, 'success');
  assert.equal(paid.payment.content, content);
  assert.ok(paid.payment.date instanceof Date);
  assert.equal((await mypay.getPaymentRequest(request.id)).status, 'success');
  await mypay.stop();
  assert.equal(seen.length, 1);
  assert.equal(seen[0].amount, 50000);
  assert.ok(seen[0].date instanceof Date);
});

test('remembers transfers through a store, in the format of the old version', async () => {
  const data = new Map();
  const store = {
    get: async (key) => data.get(key) ?? null,
    set: async (key, value) => data.set(key, value),
  };
  const first = await start({ store });
  await first.simulatePayment({ amount: 1000, content: 'a' });
  await first.stop();
  const [saved] = JSON.parse(data.get('payments'));
  assert.deepEqual(Object.keys(saved).sort(), [
    'account_receiver',
    'amount',
    'content',
    'date',
    'gate',
    'transaction_id',
  ]);

  const second = await start({ store });
  await second.simulatePayment({ amount: 2000, content: 'b' });
  await second.stop();
  assert.equal(JSON.parse(data.get('payments')).length, 2);

  // Banks use a reference again after months, so the ids of old transfers stay as they are.
  const days = (count) => new Date(Date.now() - count * 864e5).toISOString();
  const known = [
    { ...saved, transaction_id: 'X#20260101-5', amount: 5, date: days(30) },
    { ...saved, transaction_id: 'X', date: days(120) },
  ];
  data.set('payments', JSON.stringify(known));
  const third = await start({ store });
  await third.simulatePayment({ amount: 3000, content: 'c' });
  await third.stop();
  const ids = JSON.parse(data.get('payments')).map((payment) => payment.transaction_id);
  assert.deepEqual(ids.slice(1), ['X#20260101-5', 'X']);
});

test('stores a transfer only after it was reported', async () => {
  const steps = [];
  const mypay = await start({
    onPayment: async () => {
      await new Promise((resolve) => setTimeout(resolve, 200));
      steps.push('reported');
    },
    store: { get: async () => null, set: async (_, value) => steps.push(JSON.parse(value).length) },
  });
  await mypay.simulatePayment({ amount: 1000, content: 'a' });
  await mypay.stop();
  assert.deepEqual(steps, ['reported', 1]);
});

test('survives a failing onPayment and a failing store', async (t) => {
  const log = t.mock.method(console, 'error', () => {});
  let count = 0;
  const mypay = await start({
    onPayment: async () => {
      if (++count === 1) throw new Error('db down');
    },
    store: {
      get: async () => null,
      set: async () => {
        throw new Error('disk full');
      },
    },
  });
  await mypay.simulatePayment({ amount: 1000, content: 'a' });
  await mypay.simulatePayment({ amount: 1000, content: 'b' });
  await mypay.stop();
  assert.equal(count, 3);
  assert.ok(log.mock.callCount() >= 3);
});

test('rejects bad options and bad calls with a status', async () => {
  await assert.rejects(start({ gateways: [{ ...gateway, device_id: undefined }] }), /device_id/);
  await assert.rejects(start({ gateways: [gateway, gateway] }), /Duplicate/);
  await assert.rejects(start({ gateways: [{ ...gateway, type: 'TEST' }] }), /TEST|type/);
  const mypay = await start();
  await assert.rejects(mypay.simulatePayment({ amount: 0, content: 'x' }), { status: 400 });
  await assert.rejects(mypay.getPaymentRequest('nope'), { status: 404 });
  await assert.rejects(mypay.getPaymentRequest('\ud800'), { status: 400 });
  await assert.rejects(mypay.createPaymentRequest({ amount: 50000, gatewayName: 'nope' }));

  const real = await start({ gateways: [gateway], simulator: false });
  assert.deepEqual((await real.getTargets()).map((target) => target.accountNo), ['123456789']);
  await assert.rejects(real.simulatePayment({ amount: 1, content: 'x' }), /Simulator/);
});

test('stop works inside onPayment', async () => {
  let mypay;
  const stopped = new Promise((resolve) => {
    start({ onPayment: () => mypay.stop().then(resolve) }).then((started) => {
      mypay = started;
      return mypay.simulatePayment({ amount: 1000, content: 'a' });
    });
  });
  await stopped;
});

test('calls fail after stop, and a missing program is reported', async (t) => {
  const mypay = await start();
  await mypay.stop();
  await assert.rejects(mypay.getTargets(), /has stopped/);

  t.mock.method(console, 'error', () => {});
  const before = process.env.MYPAY_BINARY;
  after(() => (process.env.MYPAY_BINARY = before));
  process.env.MYPAY_BINARY = './does-not-exist';
  await assert.rejects(start(), /could not start/);
});

test('reports the state of a login, and never calls a bank past a wrong proxy', async () => {
  const mypay = await start({
    gateways: [{ ...gateway, name: 'vt_1', type: 'VIETINBANK', proxy: 'home' }],
    proxies: [{ name: 'home', schema: 'htp', ip: '127.0.0.1', port: '1' }],
  });
  assert.ok((await mypay.getStatus('vt_1')).updatedAt instanceof Date);
  assert.equal(await mypay.answerLogin('vt_1', 'unknown', '1'), false);
  let login = await mypay.startLogin('vt_1');
  while (login.connecting) login = await mypay.getLoginState('vt_1');
  assert.match(login.error, /schema of proxy home/);
  assert.equal(login.connected, false);
});

test('output that is not JSON does not end the app', async (t) => {
  t.mock.method(console, 'error', () => {});
  const before = process.env.MYPAY_BINARY;
  after(() => {
    process.env.MYPAY_BINARY = before;
    delete process.env.NODE_OPTIONS;
  });
  // Node itself, as a program that writes something else.
  const script = encodeURIComponent('console.log("{oops"); process.exit(3)');
  process.env.MYPAY_BINARY = process.execPath;
  process.env.NODE_OPTIONS = `--import=data:text/javascript,${script}`;
  await assert.rejects(start(), /code 3/);
});

test('failed callbacks stay out of subsequent snapshots', async (t) => {
  t.mock.method(console, 'error', () => {});
  const attempts = [];
  let saved;
  const mypay = await start({
    onPayment(payment) {
      attempts.push(payment.content);
      if (payment.content === 'a') throw new Error('offline');
    },
    store: { get: async () => null, set: async (_, value) => { saved = JSON.parse(value); } },
  });
  await mypay.simulatePayment({ amount: 1000, content: 'a' });
  await mypay.simulatePayment({ amount: 1000, content: 'b' });
  await mypay.stop();
  assert.deepEqual(attempts, ['a', 'a', 'a', 'b']);
  assert.deepEqual(saved.map((p) => p.content), ['b']);
});
