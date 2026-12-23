# 前回の結果をログに出してから、新しいコミットを待って tests/lab.txt の行 (cargo test の引数) を並べて実行する。
if (Test-Path out) { Get-ChildItem out | ForEach-Object { "##### $($_.Name)"; Get-Content $_ -Encoding utf8 } }
Remove-Item -Recurse -Force out -ErrorAction Ignore
if (Select-String -Path tests/lab.txt -SimpleMatch "stop $env:RUNNER_NAME" -Quiet) { exit 0 }
$last = Get-Content last.txt -ErrorAction Ignore
$end = (Get-Date).AddMinutes(25)
while ((Get-Date) -lt $end) {
    git fetch -q origin $env:GITHUB_REF_NAME
    $now = git rev-parse FETCH_HEAD
    if ($now -ne $last) { break }
    Start-Sleep 4
}
if ($now -eq $last) { exit 0 }
Set-Content last.txt $now
git checkout -q -f FETCH_HEAD
New-Item -ItemType Directory out | Out-Null
Set-Content out/0.txt $now
cargo test --release --no-run *> out/build.txt
$n = 0
$jobs = Get-Content tests/lab.txt | Where-Object { $_ -and $_ -notlike 'stop*' } | ForEach-Object {
    $n++
    Start-Process cargo -ArgumentList (@('test', '--release') + $_.Split(' ')) -NoNewWindow -PassThru -RedirectStandardOutput "out/$n.txt" -RedirectStandardError "out/$n.err.txt"
}
$jobs | ForEach-Object { $_ | Wait-Process -Timeout 600 -ErrorAction Ignore }
exit 0
