<?php
// Single-file sample shop. Run: php -S 0.0.0.0:4000 index.php
declare(strict_types=1);

function env(string $key, ?string $default = null): string
{
    $value = getenv($key) ?: $default;
    if ($value === null) {
        throw new RuntimeException("Environment variable $key is missing");
    }
    return $value;
}

function sendJson(mixed $data, int $status = 200): never
{
    http_response_code($status);
    header('Content-Type: application/json');
    echo json_encode($data);
    exit;
}

// Banks can add words or spaces and change the letter case of a description.
function normalize(string $value): string
{
    return preg_replace('/[^A-Z0-9]/', '', strtoupper($value));
}

$db = new PDO('sqlite:' . env('DB_PATH', __DIR__ . '/shop.db'));
$db->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
// UNIQUE transaction_id: one transaction can never pay for two orders.
$db->exec("CREATE TABLE IF NOT EXISTS orders (
  id TEXT PRIMARY KEY,
  amount INTEGER NOT NULL,
  code TEXT NOT NULL UNIQUE,
  qr_url TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending',
  transaction_id TEXT UNIQUE
)");

$columns = $db->query("PRAGMA table_info(orders)")->fetchAll(PDO::FETCH_COLUMN, 1);
foreach (['created_ms INTEGER', 'expires_ms INTEGER', 'gate TEXT', 'account TEXT'] as $definition) {
    if (!in_array(explode(' ', $definition)[0], $columns, true)) {
        $db->exec("ALTER TABLE orders ADD COLUMN $definition");
    }
}
function milliseconds(string $date): int
{
    return (int) (new DateTimeImmutable($date))->format('Uv');
}

function findOrder(PDO $db, string $id): array
{
    $db->prepare("UPDATE orders SET status = 'expired' WHERE id = ? AND status = 'pending' AND (expires_ms IS NULL OR expires_ms <= ?)")->execute([$id, (int) (microtime(true) * 1000)]);
    $query = $db->prepare('SELECT * FROM orders WHERE id = ?');
    $query->execute([$id]);
    $order = $query->fetch(PDO::FETCH_ASSOC);
    if (!$order) {
        http_response_code(404);
        exit('Order not found');
    }
    return $order;
}

$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
$route = $_SERVER['REQUEST_METHOD'] . ' ' . $path;

if ($route === 'POST /orders') {
    $amount = 50000; // Calculate the price on the server, never trust the browser.
    $body = file_get_contents(env('MYPAY_URL') . '/api/payment-requests', false, stream_context_create([
        'http' => [
            'method' => 'POST',
            'header' => "Content-Type: application/json\r\nAuthorization: Bearer " . env('MYPAY_API_TOKEN'),
            'content' => json_encode(['amount' => $amount, 'gatewayName' => env('MYPAY_GATEWAY')]),
            'ignore_errors' => true,
            'timeout' => 15,
        ],
    ]));
    $payment = json_decode($body ?: '', true);
    if (!isset($payment['description'], $payment['qrUrl'])) {
        http_response_code(502);
        exit('Mypay error: ' . htmlspecialchars((string) ($payment['message'] ?? 'could not connect')));
    }
    $id = bin2hex(random_bytes(16));
    $db->prepare('INSERT INTO orders (id, amount, code, qr_url, created_ms, expires_ms, gate, account) VALUES (?, ?, ?, ?, ?, ?, ?, ?)')
        ->execute([$id, $amount, $payment['description'], $payment['qrUrl'],
            milliseconds($payment['createdAt']), milliseconds($payment['expiresAt']),
            $payment['target']['type'], normalize($payment['target']['accountNo'])]);
    header("Location: /orders/$id", true, 303);
    exit;
}

if ($route === 'POST /api/mypay') {
    $raw = file_get_contents('php://input');
    $key = getenv('MYPAY_SIGNING_KEY');
    if ($key !== false && $key !== '') {
        $timestamp = $_SERVER['HTTP_X_MYPAY_TIMESTAMP'] ?? '';
        $expected = 'v1=' . hash_hmac('sha256', $timestamp . '.' . $raw, $key);
        if (!preg_match('/^[0-9]+$/D', $timestamp) || abs(time() - (int) $timestamp) > 300 ||
            !hash_equals($expected, $_SERVER['HTTP_X_MYPAY_SIGNATURE'] ?? '')) {
            sendJson(['ok' => false], 401);
        }
    }
    $input = json_decode($raw, true);
    $payment = $input['payment'] ?? null;
    if (!hash_equals(env('MYPAY_WEBHOOK_TOKEN'), (string) ($input['token'] ?? '')) || !$payment) {
        sendJson(['ok' => false], 401);
    }
    preg_match_all('/(?=(PAY[A-HJ-NP-Z2-9]{9}))/', normalize($payment['content']), $matches);
    $codes = array_values(array_unique($matches[1]));
    $allowTest = getenv('MYPAY_GATEWAY') === 'test_bank' && getenv('APP_ENV') !== 'production';
    if (count($codes) > 1) {
        error_log('Ambiguous payment requires manual review');
    }
    if (count($codes) !== 1 || empty($payment['date']) || empty(trim($payment['transaction_id'] ?? '')) ||
        ($payment['gate'] === 'TEST' && !$allowTest)) {
        sendJson(['ok' => true]);
    }
    $time = milliseconds($payment['date']);
    $query = $db->prepare("SELECT * FROM orders WHERE code = ? AND amount = ? AND status = 'pending'");
    $query->execute([$codes[0], $payment['amount']]);
    if (($order = $query->fetch(PDO::FETCH_ASSOC)) && $time <= microtime(true) * 1000 + 120000) {
        // OR IGNORE: if Mypay sends a transaction again, no second order is paid.
        $update = $db->prepare("UPDATE OR IGNORE orders SET status = 'paid', transaction_id = ? WHERE id = ? AND status = 'pending' AND expires_ms > ? AND CAST(? AS INTEGER) >= created_ms - 120000 AND ? < expires_ms AND gate = ? AND account = ?");
        $update->execute([$payment['transaction_id'], $order['id'], (int) (microtime(true) * 1000),
            $time, $time, $payment['gate'], normalize($payment['account_receiver'])]);
        if ($update->rowCount() === 1) {
            error_log("Order {$order['id']} is paid"); // Deliver the order here.
        }
    }
    // Always answer 200 once handled, otherwise Mypay sends it again.
    sendJson(['ok' => true]);
}

if (preg_match('#^GET /api/orders/([a-f0-9]{32})$#', $route, $match)) {
    sendJson(['status' => findOrder($db, $match[1])['status']]);
}

if (preg_match('#^GET /orders/([a-f0-9]{32})$#', $route, $match)) {
    $order = findOrder($db, $match[1]);
    header('Content-Type: text/html; charset=utf-8');
    if ($order['status'] === 'expired') exit('<h1>Expired</h1>');
    if ($order['status'] === 'paid') {
        exit('<h1>Paid</h1>');
    }
    $money = number_format((int) $order['amount'], 0, '.', ',');
    $qr = htmlspecialchars($order['qr_url']);
    $code = htmlspecialchars($order['code']);
    echo "<h1>Scan to pay {$money} ₫</h1><img src=\"$qr\" width=\"280\" alt=\"QR code\">
<p>Transfer description: <b>$code</b></p>
<script>
  setInterval(async () => {
    const res = await fetch('/api/orders/{$order['id']}');
    if ((await res.json()).status !== 'pending') location.reload();
  }, 3000);
</script>";
    exit;
}

if ($route === 'GET /') {
    header('Content-Type: text/html; charset=utf-8');
    exit('<form method="post" action="/orders"><button>Buy for 50,000 ₫</button></form>');
}

http_response_code(404);
