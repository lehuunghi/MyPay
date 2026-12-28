// Sample shop: create an order, show the QR code, receive the webhook and mark the order as paid exactly once.
import { createHash, createHmac, randomUUID, timingSafeEqual } from 'node:crypto';
import { DatabaseSync } from 'node:sqlite';
import express from 'express';

const { MYPAY_URL, MYPAY_API_TOKEN, MYPAY_WEBHOOK_TOKEN, MYPAY_GATEWAY } = process.env;
for (const key of ['MYPAY_URL', 'MYPAY_API_TOKEN', 'MYPAY_WEBHOOK_TOKEN']) {
  if (!process.env[key]) throw new Error(`${key} is missing in .env`);
}

const db = new DatabaseSync(process.env.DB_PATH || 'shop.db');
// UNIQUE transaction_id: one transaction can never pay for two orders.
db.exec(`CREATE TABLE IF NOT EXISTS orders (
  id TEXT PRIMARY KEY,
  amount INTEGER NOT NULL,
  code TEXT NOT NULL UNIQUE,
  qr_url TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending',
  transaction_id TEXT UNIQUE
)`);
// Older pending orders have no verifiable payment window.
if (!db.prepare("SELECT 1 FROM pragma_table_info('orders') WHERE name = 'created_ms'").get()) {
  db.exec('ALTER TABLE orders ADD COLUMN created_ms INTEGER');
}
if (!db.prepare("SELECT 1 FROM pragma_table_info('orders') WHERE name = 'expires_ms'").get()) {
  db.exec('ALTER TABLE orders ADD COLUMN expires_ms INTEGER');
}
if (!db.prepare("SELECT 1 FROM pragma_table_info('orders') WHERE name = 'gate'").get()) {
  db.exec('ALTER TABLE orders ADD COLUMN gate TEXT');
}
if (!db.prepare("SELECT 1 FROM pragma_table_info('orders') WHERE name = 'account'").get()) {
  db.exec('ALTER TABLE orders ADD COLUMN account TEXT');
}

const digest = (value) => createHash('sha256').update(String(value)).digest();
const sameSecret = (a, b) => timingSafeEqual(digest(a), digest(b));
// Banks can add words or spaces and change the letter case of a description.
const normalize = (value) =>
  String(value)
    .toUpperCase()
    .replace(/[^A-Z0-9]/g, '');

const app = express();
app.use(express.json({verify(req, _res, raw) { req.rawBody = raw; }}));

app.post('/orders', async (_req, res, next) => {
  try {
    const amount = 50000; // Calculate the price on the server, never trust the browser.
    const response = await fetch(`${MYPAY_URL}/api/payment-requests`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${MYPAY_API_TOKEN}`,
      },
      body: JSON.stringify({ amount, gatewayName: MYPAY_GATEWAY }),
    });
    const payment = await response.json();
    if (!response.ok) throw new Error(`Mypay: ${payment.message}`);

    const id = randomUUID();
    db.prepare(
      'INSERT INTO orders (id, amount, code, qr_url, created_ms, expires_ms, gate, account) VALUES (?, ?, ?, ?, ?, ?, ?, ?)',
    ).run(
      id,
      amount,
      payment.description,
      payment.qrUrl,
      Date.parse(payment.createdAt),
      Date.parse(payment.expiresAt),
      payment.target.type,
      String(payment.target.accountNo)
        .toUpperCase()
        .replace(/[^A-Z0-9]/g, ''),
    );

    res.redirect(303, `/orders/${id}`);
  } catch (error) {
    next(error);
  }
});

app.post('/api/mypay', (req, res) => {
  const key = process.env.MYPAY_SIGNING_KEY;
  if (key) {
    const time = req.get('x-mypay-timestamp') || '';
    if (!/^\d+$/.test(time) || Math.abs(Date.now() / 1000 - Number(time)) > 300 || !req.rawBody) {
      return res.sendStatus(401);
    }
    const expected = createHmac('sha256', key).update(time + '.').update(req.rawBody).digest('hex');
    if (!sameSecret(req.get('x-mypay-signature'), 'v1=' + expected)) return res.sendStatus(401);
  }
  const { token, payment } = req.body ?? {};
  if (!sameSecret(token, MYPAY_WEBHOOK_TOKEN) || !payment) {
    return res.sendStatus(401);
  }
  const content = normalize(payment.content);
  const codes = new Set(
    Array.from(content.matchAll(/(?=(PAY[A-HJ-NP-Z2-9]{9}))/g), (m) => m[1]),
  );
  const time = Date.parse(payment.date);
  const allowTest =
    process.env.MYPAY_GATEWAY === 'test_bank' && process.env.NODE_ENV !== 'production';
  const order =
    codes.size === 1 &&
    Number.isFinite(time) &&
    time <= Date.now() + 120000 &&
    typeof payment.transaction_id === 'string' &&
    payment.transaction_id.trim() &&
    (payment.gate !== 'TEST' || allowTest)
      ? db
          .prepare("SELECT * FROM orders WHERE code = ? AND amount = ? AND status = 'pending'")
          .get([...codes][0], payment.amount)
      : undefined;
  if (codes.size > 1) console.warn('Ambiguous payment requires manual review');
  if (order) {
    // OR IGNORE: if Mypay sends a transaction again, no second order is paid.
    const { changes } = db
      .prepare(
        "UPDATE OR IGNORE orders SET status = 'paid', transaction_id = ? WHERE id = ? AND status = 'pending' AND expires_ms > ? AND CAST(? AS INTEGER) >= created_ms - 120000 AND ? < expires_ms AND gate = ? AND account = ?",
      )
      .run(
        payment.transaction_id,
        order.id,
        Date.now(),
        time,
        time,
        payment.gate,
        normalize(payment.account_receiver),
      );
    if (changes) console.log(`Order ${order.id} is paid`); // Deliver the order here.
  }
  // Always answer 200 once handled, otherwise Mypay sends it again.
  res.sendStatus(200);
});

app.get('/api/orders/:id', (req, res) => {
  db.prepare(
    "UPDATE orders SET status = 'expired' WHERE id = ? AND status = 'pending' AND (expires_ms IS NULL OR expires_ms <= ?)",
  ).run(req.params.id, Date.now());
  const order = db.prepare('SELECT status FROM orders WHERE id = ?').get(req.params.id);
  if (!order) return res.sendStatus(404);
  res.json(order);
});

app.get('/orders/:id', (req, res) => {
  db.prepare(
    "UPDATE orders SET status = 'expired' WHERE id = ? AND status = 'pending' AND (expires_ms IS NULL OR expires_ms <= ?)",
  ).run(req.params.id, Date.now());
  const order = db.prepare('SELECT * FROM orders WHERE id = ?').get(req.params.id);
  if (!order) return res.sendStatus(404);
  if (order.status === 'expired') return res.send('<h1>Expired</h1>');
  if (order.status === 'paid') return res.send('<h1>Paid</h1>');
  res.send(`<h1>Scan to pay ${order.amount.toLocaleString('en-US')} ₫</h1>
<img src="${order.qr_url.replaceAll('&', '&amp;').replaceAll('"', '&quot;')}" width="280" alt="QR code" />
<p>Transfer description: <b>${order.code.replaceAll('<', '&lt;')}</b></p>
<script>
  setInterval(async () => {
    const res = await fetch('/api/orders/${order.id}');
    if ((await res.json()).status !== 'pending') location.reload();
  }, 3000);
</script>`);
});

app.get('/', (_req, res) =>
  res.send('<form method="post" action="/orders"><button>Buy for 50,000 ₫</button></form>'),
);

const port = process.env.PORT || 4000;
export const server = app.listen(port, () => console.log(`Sample shop: http://localhost:${port}`));
