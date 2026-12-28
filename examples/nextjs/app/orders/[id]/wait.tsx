'use client';
import { useRouter } from 'next/navigation';
import { useEffect } from 'react';

export function WaitForPayment({ id }: { id: string }) {
  const router = useRouter();
  useEffect(() => {
    const timer = setInterval(async () => {
      const response = await fetch(`/api/orders/${id}`);
      if ((await response.json()).status !== 'pending') router.refresh();
    }, 3000);
    return () => clearInterval(timer);
  }, [id, router]);
  return null;
}
