import { DatabaseSync } from 'node:sqlite';

export type Order = {
  id: string;
  amount: number;
  code: string;
  qr_url: string;
  status: 'pending' | 'paid' | 'expired';
};

let db: DatabaseSync | undefined;

// shortcut: SQLite on local disk; use Postgres/MySQL on serverless hosts such as Vercel.
export function orders() {
  if (!db) {
    db = new DatabaseSync(process.env.DB_PATH || 'shop.db');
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
    if (
      !db.prepare("SELECT 1 FROM pragma_table_info('orders') WHERE name = 'created_ms'").get()
    ) {
      db.exec('ALTER TABLE orders ADD COLUMN created_ms INTEGER');
    }
    if (
      !db.prepare("SELECT 1 FROM pragma_table_info('orders') WHERE name = 'expires_ms'").get()
    ) {
      db.exec('ALTER TABLE orders ADD COLUMN expires_ms INTEGER');
    }
    if (!db.prepare("SELECT 1 FROM pragma_table_info('orders') WHERE name = 'gate'").get()) {
      db.exec('ALTER TABLE orders ADD COLUMN gate TEXT');
    }
    if (
      !db.prepare("SELECT 1 FROM pragma_table_info('orders') WHERE name = 'account'").get()
    ) {
      db.exec('ALTER TABLE orders ADD COLUMN account TEXT');
    }
  }
  return db;
}

export function findOrder(id: string) {
  orders()
    .prepare(
      "UPDATE orders SET status = 'expired' WHERE id = ? AND status = 'pending' AND (expires_ms IS NULL OR expires_ms <= ?)",
    )
    .run(id, Date.now());
  return orders().prepare('SELECT * FROM orders WHERE id = ?').get(id) as Order | undefined;
}
