# irm https://github.com/lehuunghi/MyPay/releases/latest/download/install.ps1 | iex
# ASCII only: Windows PowerShell 5.1 misreads accented text piped from irm.
& {
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'
  $release = 'https://github.com/lehuunghi/MyPay/releases/latest/download'
  $dir = if ($env:MYPAY_DIR) { $env:MYPAY_DIR } else { Join-Path $env:USERPROFILE 'mypay' }
  $program = Join-Path $dir 'mypay.exe'
  $newProgram = Join-Path $dir '.mypay-download.exe'
  $compose = Join-Path $dir 'docker-compose.yml'
  $newCompose = Join-Path $dir '.docker-compose.yml.new'
  $paymentsFile = Join-Path $dir '.payments.json.tmp'
  $icon = Join-Path $dir 'mypay.ico'

  # Mypay keeps passwords here, and other accounts can read a new folder like D:\mypay.
  function New-DataFolder {
    New-Item -ItemType Directory -Force $dir | Out-Null
    if (Get-ChildItem -Force $dir) { return }
    $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    # SYSTEM and Administrators by number, because their names depend on the language.
    icacls (Get-Item -Force $dir).FullName.TrimEnd('\') /inheritance:r /grant:r "*${me}:(OI)(CI)F" '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
    if ($LASTEXITCODE) { Write-Host "Other accounts of this computer may be able to read $dir." }
  }

  # First installation only: a shop that already uses an address must keep it.
  function Set-FreePort {
    if ((Test-Path (Join-Path $dir 'config')) -or (Test-Path (Join-Path $dir '.env'))) { return }
    $used = [Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners().Port
    $port = 3001..3100 | Where-Object { $_ -notin $used } | Select-Object -First 1
    if ($port -gt 3001) {
      Set-Content (Join-Path $dir '.env') "PORT=$port" -Encoding ASCII
      Write-Host "Another program uses port 3001, so Mypay uses port $port."
    }
  }

  # Mypay leaves its own file away when .env has every secret.
  function Show-Password($lines) {
    $envFile = Join-Path $dir '.env'
    if ((Test-Path $envFile) -and (Select-String '^\s*ADMIN_PASSWORD\s*=\s*["'']?[^\s"''#]' $envFile)) {
      Write-Host "Dashboard password: the one in $envFile"
      return
    }
    $password = $lines | Select-String '^ADMIN_PASSWORD=(.+)' | ForEach-Object { $_.Matches[0].Groups[1].Value }
    if ($password) { Write-Host "Dashboard password: $password" }
  }

  # Mypay on the desktop and in the Start menu: the dashboard in a window of its own.
  function Add-Shortcut($url) {
    try {
      $isUpdate = Test-Path $icon
      if (-not $isUpdate) { Invoke-WebRequest "$release/mypay.ico" -OutFile $icon -UseBasicParsing }
      $browser = foreach ($name in 'chrome.exe', 'msedge.exe') {
        foreach ($root in 'HKCU:', 'HKLM:') {
          (Get-ItemProperty "$root\Software\Microsoft\Windows\CurrentVersion\App Paths\$name" -ErrorAction SilentlyContinue).'(default)'
        }
      }
      $browser = $browser | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
      $shell = New-Object -ComObject WScript.Shell
      # Short names (NGUYN~1), because WScript.Shell damages accents in a path.
      $files = New-Object -ComObject Scripting.FileSystemObject
      foreach ($folder in 'Desktop', 'Programs') {
        $path = Join-Path ([Environment]::GetFolderPath($folder)) 'Mypay.lnk'
        # An update does not bring back a shortcut that the user deleted.
        if ($isUpdate -and -not (Test-Path $path)) { continue }
        $link = $shell.CreateShortcut((Join-Path $files.GetFolder((Split-Path $path)).ShortPath 'Mypay.lnk'))
        $link.TargetPath = if ($browser) { $browser } else { 'explorer.exe' }
        $link.Arguments = if ($browser) { "--app=$url" } else { $url }
        $link.IconLocation = $files.GetFile($icon).ShortPath
        $link.Save()
      }
      Write-Host 'To open the dashboard, use the Mypay icon on the desktop or in the Start menu.'
    } catch {
      Write-Host "Could not create the Mypay icon, open $url instead. $($_.Exception.Message)"
    }
  }

  # throw, never exit: exit would close the user's terminal when run through iex
  try {
    if ((Test-Path (Join-Path $dir 'Cargo.toml')) -or (Test-Path (Join-Path $dir 'package.json'))) {
      throw "$dir contains source code. Set `$env:MYPAY_DIR to another folder and run this command again."
    }

    # An update keeps the version that is already installed.
    $mode = $env:MYPAY_MODE
    if (-not $mode) {
      if (Test-Path $compose) { $mode = 'docker' }
      elseif (Test-Path $program) { $mode = 'app' }
      else {
        Write-Host "Both versions start with this computer and again if they stop.`n"
        Write-Host '  1) App     light, no Docker needed (MB Bank, ACB and Techcombank use your Chrome or Edge)'
        Write-Host "  2) Docker  separate from the rest of the computer, brings its own browser`n"
        $mode = if ((Read-Host 'Which one? [1]').Trim() -eq '2') { 'docker' } else { 'app' }
      }
    }
    if ($mode -notin 'app', 'docker') { throw 'MYPAY_MODE must be app or docker.' }

    if ($mode -eq 'app') {
      New-DataFolder
      Set-FreePort
      Write-Host 'Downloading Mypay...'
      Invoke-WebRequest "$release/mypay-win32-x64.exe" -OutFile $newProgram -UseBasicParsing
      # PowerShell ISE takes any message of a program for an error. Exit codes are checked instead.
      $ErrorActionPreference = 'Continue'
      $oldDir = $env:MYPAY_DIR
      $env:MYPAY_DIR = $dir
      try { & $newProgram install } finally { $env:MYPAY_DIR = $oldDir }
      if ($LASTEXITCODE) { throw 'see the reason above.' }
      Write-Host ''
      Show-Password (Get-Content (Join-Path $dir 'config\mypay.env') -ErrorAction SilentlyContinue)
      $port = '.env', 'config\mypay.env' | ForEach-Object { Join-Path $dir $_ } | Where-Object { Test-Path $_ } |
        ForEach-Object { Select-String '^\s*PORT\s*=\s*["'']?(\d+)' $_ } |
        Select-Object -First 1 | ForEach-Object { $_.Matches[0].Groups[1].Value }
      if (-not $port) { $port = 3001 }
      Add-Shortcut "http://localhost:$port"
      Write-Host "Your data is in $dir. Keep this folder private."
      Write-Host 'To update, run the same command again.'
      return
    }

    if (-not (Get-Command docker -ErrorAction SilentlyContinue)) {
      throw 'Docker is not installed. Get Docker Desktop at https://www.docker.com/products/docker-desktop/ , open it and run this command again.'
    }
    cmd /c 'docker info >nul 2>&1'
    if ($LASTEXITCODE) { throw 'Docker is not running. Open Docker Desktop, wait until it is ready and run this command again.' }

    New-DataFolder
    Set-FreePort
    Invoke-WebRequest "$release/docker-compose.yml" -OutFile $newCompose -UseBasicParsing
    # As above, because Docker writes its progress as messages.
    $ErrorActionPreference = 'Continue'

    Write-Host 'Downloading Mypay, the first time can take a few minutes...'
    docker compose -f $newCompose pull
    if ($LASTEXITCODE) { throw 'Could not download Mypay. Check your network and run this command again.' }

    # Version 0.1 kept the transactions in Redis.
    if ((Test-Path $compose) -and -not (Test-Path (Join-Path $dir 'config\mypay.db')) -and
      ((docker compose -f $compose config --services) -contains 'redis')) {
      Write-Host 'Moving the transaction history from Redis to the new version...'
      # cmd, because PowerShell 5.1 pipes and redirects break accents
      $env:MYPAY_OLD = $compose
      $env:MYPAY_NEW = $newCompose
      $env:MYPAY_PAYMENTS = $paymentsFile
      docker compose -f $compose up -d redis
      Start-Sleep 2
      cmd /c 'docker compose -f "%MYPAY_OLD%" exec -T redis redis-cli --raw get payments > "%MYPAY_PAYMENTS%"'
      if ($LASTEXITCODE) { throw 'Could not read the transaction history from Redis. Your old data is untouched, run this command again.' }
      cmd /c 'docker compose -f "%MYPAY_NEW%" run --rm -T app mypay import-payments < "%MYPAY_PAYMENTS%"'
      if ($LASTEXITCODE) { throw 'Could not move the transaction history to the new version. Your old data is untouched, run this command again.' }
    }

    $isFirst = -not ((Test-Path $compose) -and (Test-Path (Join-Path $dir 'config\config.yml')))
    Move-Item -Path $newCompose -Destination $compose -Force -ErrorAction Stop
    docker compose -f $compose up -d --no-build --remove-orphans
    if ($LASTEXITCODE) { throw "Could not start Mypay. If another program uses port 3001, add the line PORT=3002 to $dir\.env and run this command again." }

    $url = "http://$(docker compose -f $compose port app 3001)"
    $ready = $false
    for ($i = 0; $i -lt 60 -and -not $ready; $i++) {
      curl.exe -s -o NUL -m 2 --noproxy '*' $url
      $ready = $LASTEXITCODE -eq 0
      if (-not $ready) { Start-Sleep 1 }
    }
    if (-not $ready) { throw "Mypay did not start. To see why: docker compose -f `"$compose`" logs --tail 50 app" }

    Write-Host "`nMypay is running: $url" -ForegroundColor Green
    Show-Password (docker compose -f $compose exec -T app sh -c 'cat config/mypay.env 2>/dev/null')
    Add-Shortcut $url
    # Docker starts Mypay again by itself, but only once Docker Desktop is running.
    # An update does not bring back what the user turned off.
    if ($isFirst) {
      cmd /c 'docker desktop version >nul 2>&1'
      if (-not $LASTEXITCODE) {
        Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' 'Docker Desktop for Mypay' 'conhost.exe --headless docker.exe desktop start'
        Write-Host 'Docker Desktop now starts when you log in. To undo: Task Manager > Startup apps > Docker Desktop for Mypay'
      } else {
        Write-Host 'To keep Mypay always on, set Docker to start when you log in.'
      }
    }
    Write-Host "Your data is in $dir. Keep this folder private."
    Write-Host 'To update, run the same command again.'
  } catch {
    Write-Host "`nInstallation failed: $($_.Exception.Message)" -ForegroundColor Red
  } finally {
    Remove-Item -Path $newProgram, $newCompose, $paymentsFile -Force -ErrorAction SilentlyContinue
    Remove-Item Env:MYPAY_OLD, Env:MYPAY_NEW, Env:MYPAY_PAYMENTS -ErrorAction SilentlyContinue
  }
}
