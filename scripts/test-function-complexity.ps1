$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) "function-complexity-$([Guid]::NewGuid().ToString('N'))"
$check = Join-Path $PSScriptRoot 'check-function-complexity.ps1'
[void](New-Item -ItemType Directory -Path (Join-Path $root 'src/tests') -Force)
try {
    # The function itself, three arms, a guard, `&&`, two `||`, `for`, `while` and `?` make 11.
    # Text, comments, declarations without a body and tests do not count.
    @'
fn counted<T>(input: [u8; 2], other: T) -> Option<u8> where T: Copy {
    let text = "if && || ? =>"; // if for while
    let raw = r#"fn hidden() { if "x" => }"#; /* while && */
    let brace = '{';
    match input[0] {
        0 if input[1] == 1 && text.is_empty() || raw.is_empty() || brace == ' ' => return None,
        1 => return Some(1),
        _ => {}
    }
    for _ in 0..2 { while brace == '}' {} }
    Some(input.first().copied()?)
}
trait Declared { fn nothing(&self, bytes: [u8; 4]); }
fn plain<'a>(value: &'a str) -> &'a str { value }
#[cfg(test)]
mod tests { fn ignored() { if true { if true { if true {} } } } }
#[cfg(windows)]
fn platform() {}
'@ | Set-Content (Join-Path $root 'src/lib.rs')
    'fn ignored() { if true { if true { if true { if true {} } } } }' | Set-Content (Join-Path $root 'src/tests/more.rs')

    $report = @(& $check -Root $root -MaximumBranches 11 -MaximumShare 100 -Top 9)
    $expected = @('  11 branches   12 lines  counted  src/lib.rs:1',
        '   1 branches    1 lines  plain  src/lib.rs:14',
        '   1 branches    1 lines  platform  src/lib.rs:18')
    $listed = @($report | Select-Object -SkipLast 1 | Sort-Object -Descending)
    if (Compare-Object $listed $expected) { throw "Unexpected report: $($listed -join '; ')" }

    foreach ($limits in @{ MaximumBranches = 10; MaximumShare = 100 }, @{ MaximumBranches = 11; MaximumShare = 80 }) {
        $rejected = $false
        try { & $check -Root $root @limits *> $null } catch { $rejected = $true }
        if (-not $rejected) { throw "Limits were not enforced: $($limits | Out-String)" }
    }
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
'Function-complexity tests passed.'
