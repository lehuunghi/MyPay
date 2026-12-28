import { createHash, createHmac, timingSafeEqual } from 'node:crypto';
import { type Order, orders } from '../../../lib/orders';

const digest = (value: unknown) => createHash('sha256').update(String(value)).digest();
// Banks can add words or spaces and change the letter case of a description.
const normalize = (value: unknown) =>
  String(value)
    .toUpperCase()
    .replace(/[^A-Z0-9]/g, '');

export async function POST(request: Request) {
  const raw = Buffer.from(await request.arrayBuffer());
  const key = process.env.MYPAY_SIGNING_KEY;
  if (key) {
    const time = request.headers.get('x-mypay-timestamp') || '';
    const expected = createHmac('sha256', key).update(time + '.').update(raw).digest('hex');
    if (!/^\d+$/.test(time) || Math.abs(Date.now() / 1000 - Number(time)) > 300 ||
        !timingSafeEqual(digest(request.headers.get('x-mypay-signature')), digest('v1=' + expected))) {
      return new Response(null, { status: 401 });
    }
  }
  const { token, payment } = (await new Response(raw).json().catch(() => null)) ?? {};
  const secret = process.env.MYPAY_WEBHOOK_TOKEN;
  if (!secret || !payment || !timingSafeEqual(digest(token), digest(secret))) {
    return new Response(null, { status: 401 });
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
      ? (orders()
          .prepare("SELECT * FROM orders WHERE code = ? AND amount = ? AND status = 'pending'")
          .get([...codes][0], payment.amount) as Order | undefined)
      : undefined;
  if (codes.size > 1) console.warn('Ambiguous payment requires manual review');
  if (order) {
    // OR IGNORE: if Mypay sends a transaction again, no second order is paid.
    const { changes } = orders()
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
  return Response.json({ ok: true });
}
