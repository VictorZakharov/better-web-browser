<#
.SYNOPSIS
Keeps complex functions from coming back.

.DESCRIPTION
Counts the branches of every Rust function outside tests as cyclomatic complexity: one, plus one
for each `if`, `for`, `while`, `&&`, `||`, `?` and `=>`. This is what cross-browser
comparisons with lizard measure. Clippy's `cognitive_complexity` (see clippy.toml) counts nested
control flow instead and hardly notices a long `match`, so both run.

Two limits must only move downward: the branches of the most complex function, and the share of
function code that is in functions with more than ten branches.
#>
[CmdletBinding()]
param(
    [ValidateRange(1, 10000)] [int] $MaximumBranches = 44,
    [ValidateRange(0, 100)] [double] $MaximumShare = 15.5,
    # Also lists this many of the most complex functions.
    [ValidateRange(0, 100000)] [int] $Top = 0,
    [string] $Root = (Join-Path $PSScriptRoot '..')
)

$ErrorActionPreference = 'Stop'
$ComplexBranches = 10

if (-not ('Breeze.FunctionComplexity' -as [type])) {
    Add-Type -TypeDefinition @'
using System.Collections.Generic;
using System.Text.RegularExpressions;

namespace Breeze {
    public sealed class FunctionInfo {
        public string Name, File;
        public int Line, Branches = 1, Depth, Groups;
        public HashSet<int> CodeLines = new HashSet<int>();
        public int Lines { get { return CodeLines.Count; } }
    }

    public static class FunctionComplexity {
        struct Token { public string Text; public int First, Last; }

        static readonly Regex Lexer = new Regex(
            @"\s+|//[^\n]*|/\*.*?\*/" +
            @"|(?<text>[bc]?r(?<hash>\#*)"".*?""\k<hash>|[bc]?""(?:\\.|[^""\\])*""" +
            @"|b?'(?:\\(?:u\{[^}]*\}|x..|.)|[^'\\])')" +
            @"|(?<code>'?[A-Za-z_]\w*|\d\w*(?:\.\d\w*)?|&&|\|\||=>|->|::|==|<=|>=|!=|.)",
            RegexOptions.Singleline | RegexOptions.Compiled | RegexOptions.ExplicitCapture);
        static readonly HashSet<string> Branching = new HashSet<string> {
            "if", "for", "while", "&&", "||", "?", "=>" };
        static readonly Regex TestAttribute = new Regex(@"^(cfg\(test\)|cfg\(all\(test\b.*|test)$");

        public static List<FunctionInfo> Read(string file, string source) {
            var tokens = WithoutTests(Tokens(source));
            var found = new List<FunctionInfo>();
            var open = new Stack<FunctionInfo>();
            FunctionInfo header = null;
            int depth = 0;
            for (int i = 0; i < tokens.Count; i++) {
                Token token = tokens[i];
                string text = token.Text;
                if (text == "fn" && i + 1 < tokens.Count && Regex.IsMatch(tokens[i + 1].Text, @"^[A-Za-z_]"))
                    header = new FunctionInfo { Name = tokens[i + 1].Text, File = file, Line = token.First };
                if (header != null) {
                    header.CodeLines.Add(token.First);
                    if (text == "(" || text == "[") header.Groups++;
                    if (text == ")" || text == "]") header.Groups--;
                    // A declaration without a body, unlike the `;` of an array type.
                    if (text == ";" && header.Groups == 0) header = null;
                    else if (text == "{") { header.Depth = depth; open.Push(header); header = null; }
                }
                if (open.Count > 0) {
                    FunctionInfo current = open.Peek();
                    for (int line = token.First; line <= token.Last; line++) current.CodeLines.Add(line);
                    if (Branching.Contains(text)) current.Branches++;
                    if (text == "}" && current.Depth == depth - 1) found.Add(open.Pop());
                }
                if (text == "{") depth++;
                if (text == "}") depth--;
            }
            return found;
        }

        static List<Token> Tokens(string source) {
            var tokens = new List<Token>();
            int line = 1;
            for (Match match = Lexer.Match(source); match.Success; match = match.NextMatch()) {
                int first = line;
                foreach (char character in match.Value) if (character == '\n') line++;
                if (match.Groups["code"].Success)
                    tokens.Add(new Token { Text = match.Value, First = first, Last = line });
                else if (match.Groups["text"].Success)
                    tokens.Add(new Token { Text = "\"\"", First = first, Last = line });
            }
            return tokens;
        }

        // Drops items marked #[test] or #[cfg(test)].
        static List<Token> WithoutTests(List<Token> tokens) {
            var kept = new List<Token>();
            for (int i = 0; i < tokens.Count; i++) {
                if (tokens[i].Text != "#" || i + 1 >= tokens.Count || tokens[i + 1].Text != "[") {
                    kept.Add(tokens[i]);
                    continue;
                }
                int end = i + 2;
                string attribute = "";
                for (int nested = 1; end < tokens.Count; end++) {
                    if (tokens[end].Text == "[") nested++;
                    if (tokens[end].Text == "]" && --nested == 0) break;
                    attribute += tokens[end].Text;
                }
                if (!TestAttribute.IsMatch(attribute)) { kept.Add(tokens[i]); continue; }
                int braces = 0, groups = 0;
                for (i = end + 1; i < tokens.Count; i++) {
                    string text = tokens[i].Text;
                    if (text == "(" || text == "[") groups++;
                    if (text == ")" || text == "]") groups--;
                    if (text == "{") braces++;
                    if (text == "}" && --braces == 0) break;
                    if (text == ";" && braces == 0 && groups == 0) break;
                }
            }
            return kept;
        }
    }
}
'@
}

$repoRoot = (Resolve-Path $Root).Path
$testPath = '(^|/)(tests?|benches|examples)(/|\.rs$)|tests?_[a-z_]*\.rs$|_tests?\.rs$|(^|/)test_'
$functions = [System.Collections.Generic.List[Breeze.FunctionInfo]]::new()
foreach ($sourceRoot in 'src', 'crates') {
    $absoluteRoot = Join-Path $repoRoot $sourceRoot
    if (-not (Test-Path -LiteralPath $absoluteRoot)) { continue }
    foreach ($file in Get-ChildItem -LiteralPath $absoluteRoot -Recurse -File -Filter '*.rs') {
        $path = [IO.Path]::GetRelativePath($repoRoot, $file.FullName).Replace('\', '/')
        if ($path -cmatch $testPath) { continue }
        $functions.AddRange([Breeze.FunctionComplexity]::Read($path, [IO.File]::ReadAllText($file.FullName)))
    }
}

$allLines = ($functions | Measure-Object -Property Lines -Sum).Sum
$complex = @($functions | Where-Object Branches -GT $ComplexBranches)
$complexLines = [int]($complex | Measure-Object -Property Lines -Sum).Sum
$share = if ($allLines) { 100 * $complexLines / $allLines } else { 0 }
foreach ($function in $functions | Sort-Object Branches -Descending | Select-Object -First $Top) {
    '{0,4} branches {1,4} lines  {2}  {3}:{4}' -f $function.Branches, $function.Lines,
        $function.Name, $function.File, $function.Line
}

$violations = @($functions | Where-Object Branches -GT $MaximumBranches | ForEach-Object {
    '{0}:{1} {2} has {3} branches; the limit is {4}' -f $_.File, $_.Line, $_.Name, $_.Branches, $MaximumBranches
})
if ($share -gt $MaximumShare) {
    $violations += '{0:n1}% of function code is in functions with more than {1} branches; the limit is {2}%. Use -Top to list them' -f
        $share, $ComplexBranches, $MaximumShare
}
if ($violations) {
    $violations | ForEach-Object { Write-Host "Function complexity: $_" -ForegroundColor Red }
    throw 'Function-complexity check failed. Split the function by responsibility instead of raising a limit.'
}
'Function-complexity check passed ({0} functions, {1:n1}% of their code in the {2} with more than {3} branches).' -f
    $functions.Count, $share, $complex.Count, $ComplexBranches
