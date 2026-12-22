# ビルドして dist\ に 2 つの exe と、配布用の zip を置く。
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
# VC++ ランタイムなしで動くようにし、ビルドした PC のフォルダ名を exe に残さない
$cargoHome = $env:CARGO_HOME ? $env:CARGO_HOME : "$HOME\.cargo"
$env:CARGO_ENCODED_RUSTFLAGS = @('-Ctarget-feature=+crt-static', "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$PSScriptRoot=src") -join [char]0x1f
cargo test --release; if ($LASTEXITCODE) { exit 1 }
cargo build --release --bin apexclip; if ($LASTEXITCODE) { exit 1 }
cargo build --release --manifest-path ui\Cargo.toml; if ($LASTEXITCODE) { exit 1 }

# アンチチートに疑われうる API が 1 つでも混入したら失敗させる
$deny = 'OpenProcess', 'ReadProcessMemory', 'WriteProcessMemory', 'CreateRemoteThread', 'VirtualAllocEx',
        'SetWindowsHookEx', 'SetWinEventHook', 'SendInput', 'keybd_event', 'mouse_event', 'NtReadVirtualMemory',
        'DebugActiveProcess', 'AttachThreadInput', 'GetAsyncKeyState', 'RegisterRawInputDevices', 'CreateToolhelp32Snapshot'
$text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$PSScriptRoot\target\release\apexclip.exe"))
$bad = $deny | Where-Object { $text.Contains($_) }
if ($bad) { Write-Error "禁止 API: $($bad -join ', ')" }

New-Item -ItemType Directory -Force dist | Out-Null
Compress-Archive target\release\apexclip.exe, ui\target\release\apexclip-ui.exe dist\ApexClip.zip -Force
Copy-Item target\release\apexclip.exe, ui\target\release\apexclip-ui.exe dist -Force
Write-Host 'OK: dist\apexclip.exe'
