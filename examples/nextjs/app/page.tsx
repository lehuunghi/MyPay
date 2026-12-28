import { randomUUID } from 'node:crypto';
import { redirect } from 'next/navigation';
import { orders } from '../lib/orders';

async function buy() {
  'use server';
  const amount = 50000; // Calculate the price on the server, never trust the browser.
  const response = await fetch(`${process.env.MYPAY_URL}/api/payment-requests`, {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      Authorization: `Bearer ${process.env.MYPAY_API_TOKEN}`,
    },
    body: JSON.stringify({
      amount,
      gatewayName: process.env.MYPAY_GATEWAY,
    }),
  });
  const payment = await response.json();
  if (!response.ok) throw new Error(`Mypay: ${payment.message}`);

  const id = randomUUID();
  orders()
    .prepare(
      'INSERT INTO orders (id, amount, code, qr_url, created_ms, expires_ms, gate, account) VALUES (?, ?, ?, ?, ?, ?, ?, ?)',
    )
    .run(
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

  redirect(`/orders/${id}`);
}

export default function Page() {
  return (
    <form action={buy}>
      <button>Buy for 50,000 ₫</button>
    </form>
  );
}
