import { findOrder } from '../../../../lib/orders';

export async function GET(
  _request: Request,
  { params }: { params: Promise<{ id: string }> },
) {
  const order = findOrder((await params).id);
  if (!order)
    return Response.json({ message: 'Order not found' }, { status: 404 });
  return Response.json({ status: order.status });
}
