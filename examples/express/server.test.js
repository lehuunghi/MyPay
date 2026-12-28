import assert from 'node:assert/strict';
import { createHmac } from 'node:crypto';
import { once } from 'node:events';
import { test } from 'node:test';

test('only a unique, timely payment on the correct bank and account settles an order', async (t) => {
  Object.assign(process.env, {
    MYPAY_URL: 'http://localhost.invalid',
    MYPAY_API_TOKEN: 'dummy',
    MYPAY_WEBHOOK_TOKEN: 'dummy',
    MYPAY_SIGNING_KEY: 'test-signing-key',
    MYPAY_GATEWAY: 'shop',
    NODE_ENV: 'production',
    DB_PATH: ':memory:',
    PORT: '0',
  });
  const { server } = await import('./server.js');
  t.after(() => server.close());
  if (!server.listening) await once(server, 'listening');
  const base = 'http://127.0.0.1:' + server.address().port;
  const http = globalThis.fetch;
  const create = async (description, expires = 900000, type = 'MBBANK') => {
    globalThis.fetch = async () =>
      Response.json({
        description,
        qrUrl: 'qr',
        target: { type, accountNo: '123' },
        createdAt: new Date(),
        expiresAt: new Date(Date.now() + expires),
      });
    try {
      const res = await http(base + '/orders', { method: 'POST', redirect: 'manual' });
      assert.equal(res.status, 303);
      const path = res.headers.get('location');
      return async () => (await (await http(base + '/api' + path)).json()).status;
    } finally {
      globalThis.fetch = http;
    }
  };
  const send = async (content, extra = {}) => {
    const payment = {
      content,
      gate: 'MBBANK',
      account_receiver: '123',
      amount: 50000,
      transaction_id: 'tx1',
      date: new Date(),
      ...extra,
    };
    const body = JSON.stringify({ token: 'dummy', payment });
    const post = (time, data) => http(base + '/api/mypay', {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-mypay-timestamp': time,
        'x-mypay-signature': 'v1=' + createHmac('sha256','test-signing-key').update(time+'.'+body).digest('hex') },
      body: data,
    });
    const now = Math.floor(Date.now()/1000);
    assert.equal((await post(now - 360, body)).status, 401);
    assert.equal((await post(now, body + ' ')).status, 401);
    const res = await post(now, body);
    assert.equal(res.status, 200);
  };
  const a = await create('PAYAAAAAAAAA');
  const b = await create('PAYBBBBBBBBB');
  const late = await create('PAYCCCCCCCCC', -100);
  const fake = await create('PAYDDDDDDDDD', 900000, 'TEST');
  await send('PAYCCCCCCCCC');
  assert.equal(await late(), 'expired');
  await send('PAYDDDDDDDDD', { gate: 'TEST' });
  assert.equal(await fake(), 'pending');
  await send('PAYAAAAAAAAA PAYBBBBBBBBB');
  await send('PAYAAAAAAAAA', { gate: 'VCBBANK' });
  await send('PAYAAAAAAAAA', { account_receiver: '456' });
  await send('PAYAAAAAAAAA', { amount: 49999 });
  await send('PAYAAAAAAAAA', { date: new Date(Date.now() - 300000) });
  assert.equal(await a(), 'pending');
  assert.equal(await b(), 'pending');
  await send('CK PAY-AAAAAAAAA');
  await send('PAYBBBBBBBBB');
  assert.equal(await a(), 'paid');
  assert.equal(await b(), 'pending');
});
