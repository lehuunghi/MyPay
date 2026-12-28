import { notFound } from 'next/navigation';
import { findOrder } from '../../../lib/orders';
import { WaitForPayment } from './wait';

export default async function OrderPage({
  params,
}: {
  params: Promise<{ id: string }>;
}) {
  const order = findOrder((await params).id);
  if (!order) notFound();
  if (order.status === 'expired') return <h1>Expired</h1>;
  if (order.status === 'paid') return <h1>Paid</h1>;
  return (
    <>
      <h1>Scan to pay {order.amount.toLocaleString('en-US')} ₫</h1>
      <img src={order.qr_url} width={280} alt="QR code" />
      <p>
        Transfer description: <b>{order.code}</b>
      </p>
      <WaitForPayment id={order.id} />
    </>
  );
}
