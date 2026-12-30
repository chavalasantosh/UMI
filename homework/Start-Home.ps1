$ErrorActionPreference = "Stop"
$HomeworkDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RootDir = Split-Path -Parent $HomeworkDir
$DataDir = Join-Path $HomeworkDir "data"
$EnvFile = Join-Path $HomeworkDir ".env"

# Load homework/.env if present
if (Test-Path $EnvFile) {
    Get-Content $EnvFile | ForEach-Object {
        $line = $_.Trim()
        if ($line -and -not $line.StartsWith("#") -and $line.Contains("=")) {
            $k, $v = $line.Split("=", 2)
            [Environment]::SetEnvironmentVariable($k.Trim(), $v.Trim(), "Process")
        }
    }
}

$tgToken = [Environment]::GetEnvironmentVariable("TELEGRAM_BOT_TOKEN")
$waToken = [Environment]::GetEnvironmentVariable("WHATSAPP_ACCESS_TOKEN")

if (-not $tgToken -and -not $waToken) {
    Write-Host "No TELEGRAM_BOT_TOKEN or WHATSAPP_ACCESS_TOKEN found in homework\.env."
    Write-Host "Starting UMI's built-in browser Messenger (Orbit / Harbor / Meadow) for local testing..."
    Set-Location $RootDir
    cargo run --locked --bin federation
    exit $LASTEXITCODE
}

Set-Location $RootDir
Write-Host "Building switch and provider binaries..."
cargo build --locked --bin switch --bin provider
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$binDir = Join-Path $RootDir "target\debug"
$switchExe = Join-Path $binDir "switch.exe"
$providerExe = Join-Path $binDir "provider.exe"

$swDir = Join-Path $DataDir "switch"
New-Item -ItemType Directory -Force -Path $swDir | Out-Null

function Ensure-Provider($name) {
    $pDir = Join-Path $DataDir $name
    New-Item -ItemType Directory -Force -Path $pDir | Out-Null
    $keyFile = Join-Path $pDir "private.pk8"
    $enrolled = Join-Path $pDir "enrolled"
    if (-not (Test-Path $keyFile)) {
        $pub = & $switchExe keygen $keyFile
        if ($LASTEXITCODE -ne 0) { throw "keygen failed for $name" }
    } else {
        $pub = & $switchExe public $keyFile
    }
    if (-not (Test-Path $enrolled)) {
        Push-Location $swDir
        $env:UMI_AUDIENCE = "homework"
        $env:UMI_STORAGE = "sqlite"
        & $switchExe approve $name $pub.Trim() | Out-Null
        Pop-Location
        Set-Content -Path $enrolled -Value $pub.Trim()
    }
    return $keyFile
}

$tgUser = if ($env:UMI_TG_USER) { $env:UMI_TG_USER } else { "me" }
$waUser = if ($env:UMI_WA_USER) { $env:UMI_WA_USER } else { "friend" }
$tgAddr = "$tgUser@telegram"
$waAddr = "$waUser@whatsapp"

$tgKey = Ensure-Provider "telegram"
$waKey = Ensure-Provider "whatsapp"

$procs = @()
try {
    # Start switch
    $swPsi = New-Object System.Diagnostics.ProcessStartInfo
    $swPsi.FileName = $switchExe
    $swPsi.Arguments = "serve"
    $swPsi.WorkingDirectory = $swDir
    $swPsi.UseShellExecute = $false
    $swPsi.RedirectStandardOutput = $true
    $swPsi.EnvironmentVariables["UMI_AUDIENCE"] = "homework"
    $swPsi.EnvironmentVariables["UMI_STORAGE"] = "sqlite"
    $swPsi.EnvironmentVariables["UMI_NETWORK_PORT"] = "0"
    $swProc = [System.Diagnostics.Process]::Start($swPsi)
    $procs += $swProc
    $swLine = $swProc.StandardOutput.ReadLine()
    $swPort = ($swLine.Split(":")[-1]).Trim()
    Write-Host "UMI switch listening on 127.0.0.1:$swPort"

    function Start-Gateway($name, $user, $keyFile) {
        $token = [guid]::NewGuid().ToString() + "-" + [guid]::NewGuid().ToString()
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $providerExe
        $psi.WorkingDirectory = (Join-Path $DataDir $name)
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.EnvironmentVariables["UMI_PROVIDER"] = $name
        $psi.EnvironmentVariables["UMI_AUDIENCE"] = "homework"
        $psi.EnvironmentVariables["UMI_NETWORK_PORT"] = $swPort
        $psi.EnvironmentVariables["UMI_PROVIDER_PORT"] = "0"
        $psi.EnvironmentVariables["UMI_SIGNING_FILE"] = $keyFile
        $psi.EnvironmentVariables["UMI_ACCOUNTS"] = "[`"$user`",`"$token`"]".Replace("[", "[[").Replace("]", "]]")
        $p = [System.Diagnostics.Process]::Start($psi)
        $line = $p.StandardOutput.ReadLine()
        $port = ($line.Split(":")[-1]).Trim()
        return @{ Proc = $p; Url = "http://127.0.0.1:$port/v1"; Token = $token }
    }

    $tgGw = Start-Gateway "telegram" $tgUser $tgKey
    $procs += $tgGw.Proc
    Write-Host "Telegram provider gateway ($tgAddr) on $($tgGw.Url)"

    $waGw = Start-Gateway "whatsapp" $waUser $waKey
    $procs += $waGw.Proc
    Write-Host "WhatsApp provider gateway ($waAddr) on $($waGw.Url)"

    if ($tgToken) {
        $env:UMI_PROVIDER_URL = $tgGw.Url
        $env:UMI_ACCOUNT_TOKEN = $tgGw.Token
        $env:UMI_DEFAULT_PEER = $waAddr
        $tgBridge = Start-Process -FilePath "py" -ArgumentList "-3", (Join-Path $HomeworkDir "telegram_bridge.py") -NoNewWindow -PassThru
        $procs += $tgBridge
    }

    if ($waToken) {
        $env:UMI_PROVIDER_URL = $waGw.Url
        $env:UMI_ACCOUNT_TOKEN = $waGw.Token
        $env:UMI_DEFAULT_PEER = $tgAddr
        $waBridge = Start-Process -FilePath "py" -ArgumentList "-3", (Join-Path $HomeworkDir "whatsapp_bridge.py") -NoNewWindow -PassThru
        $procs += $waBridge
    }

    Write-Host ""
    Write-Host "Home test running. Press Enter to stop all services."
    Read-Host | Out-Null
} finally {
    foreach ($p in $procs) {
        if ($p -and -not $p.HasExited) {
            try { $p.Kill() } catch {}
        }
    }
}
