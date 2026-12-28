# Calls POST /api/public/check the way a merchant backend would. Secrets are
# read hidden and never printed. A reply from Mypay (JSON with "paid", or
# "Invalid token" for a wrong webhook token) means Cloudflare let it through.
function Read-Secret($prompt) {
  $s = Read-Host $prompt -AsSecureString
  [Runtime.InteropServices.Marshal]::PtrToStringAuto(
    [Runtime.InteropServices.Marshal]::SecureStringToBSTR($s))
}
$baseUrl = (Read-Host 'Mypay URL (https://pay.example.com)').TrimEnd('/')
$id = Read-Host 'CF-Access-Client-Id'
$secret = Read-Secret 'CF-Access-Client-Secret'
$webhookToken = Read-Secret 'Webhook token (Enter to skip)'
if (-not $webhookToken) { $webhookToken = 'none' }

$headers = @{
  'CF-Access-Client-Id'     = $id
  'CF-Access-Client-Secret' = $secret
  'Authorization'           = "Bearer $webhookToken"
}
$body = '{"content":"MYPAYTEST0001","amount":2000}'
try {
  $r = Invoke-WebRequest -Uri "$baseUrl/api/public/check" `
    -Method Post -Headers $headers -Body $body -ContentType 'application/json' `
    -MaximumRedirection 0 -UseBasicParsing
  Write-Host "HTTP $($r.StatusCode): $($r.Content)"
} catch {
  $resp = $_.Exception.Response
  if ($resp) {
    $reader = New-Object IO.StreamReader($resp.GetResponseStream())
    Write-Host "HTTP $([int]$resp.StatusCode): $($reader.ReadToEnd())"
  } else { Write-Host $_.Exception.Message }
}
$secret = $null; $webhookToken = $null
