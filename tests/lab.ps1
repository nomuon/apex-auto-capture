# 新しいコミットを待ち、tests/lab.txt の行 (cargo test の引数) を並べて実行する。
$last = Get-Content last.txt -ErrorAction Ignore
Remove-Item -Recurse -Force out -ErrorAction Ignore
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
Set-Content out/commit.txt $now
cargo test --release --no-run *> out/build.txt
$n = 0
$jobs = Get-Content tests/lab.txt | Where-Object { $_ } | ForEach-Object {
    $n++
    $a = $_.Split(' ')
    Start-Process cargo -ArgumentList (@('test', '--release') + $a) -NoNewWindow -PassThru -RedirectStandardOutput "out/$n.txt" -RedirectStandardError "out/$n.err.txt"
}
$jobs | ForEach-Object { $_ | Wait-Process -Timeout 600 -ErrorAction Ignore }
exit 0
