# Adds the Mypay MCP server to Claude Code (user scope) using a Cloudflare
# Access service token. The secret is read hidden and never printed.
$url = (Read-Host 'Mypay URL (https://pay.example.com)').TrimEnd('/') + '/mcp'
$id = Read-Host 'CF-Access-Client-Id'
$secure = Read-Host 'CF-Access-Client-Secret' -AsSecureString
$secret = [Runtime.InteropServices.Marshal]::PtrToStringAuto(
  [Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure))

claude mcp remove mypay -s user 2>$null | Out-Null
claude mcp add --transport http -s user mypay $url `
  --header "CF-Access-Client-Id: $id" `
  --header "CF-Access-Client-Secret: $secret" | Out-Null
$secret = $null
if ($LASTEXITCODE -eq 0) { Write-Host 'Added the "mypay" MCP server to Claude Code.' }
else { Write-Host 'Could not add the MCP server.' }
