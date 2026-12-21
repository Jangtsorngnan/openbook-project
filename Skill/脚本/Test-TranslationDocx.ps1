param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string[]]$Path,

    [ValidateSet('zh', 'bilingual', 'auto')]
    [string]$Edition = 'auto',

    [int]$ExpectedFootnotes = -1,

    [switch]$RequireImages
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Get-EntryText {
    param($Archive, [string]$Name)
    $entry = $Archive.GetEntry($Name)
    if ($null -eq $entry) { return $null }
    $reader = [System.IO.StreamReader]::new($entry.Open())
    try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
}

function Get-PositiveIds {
    param([xml]$Xml, [string]$XPath, $NamespaceManager)
    $ids = [System.Collections.Generic.HashSet[int]]::new()
    foreach ($node in $Xml.SelectNodes($XPath, $NamespaceManager)) {
        $raw = $node.GetAttribute('id', 'http://schemas.openxmlformats.org/wordprocessingml/2006/main')
        $value = 0
        if ([int]::TryParse($raw, [ref]$value) -and $value -gt 0) { [void]$ids.Add($value) }
    }
    return $ids
}

$overallFailure = $false

foreach ($item in $Path) {
    $resolved = (Resolve-Path -LiteralPath $item).Path
    $errors = [System.Collections.Generic.List[string]]::new()
    $warnings = [System.Collections.Generic.List[string]]::new()
    $archive = [System.IO.Compression.ZipFile]::OpenRead($resolved)

    try {
        $documentText = Get-EntryText $archive 'word/document.xml'
        if (-not $documentText) {
            $errors.Add('缺少 word/document.xml，不是有效的 DOCX 主文档。')
            continue
        }

        [xml]$document = $documentText
        $ns = [System.Xml.XmlNamespaceManager]::new($document.NameTable)
        $ns.AddNamespace('w', 'http://schemas.openxmlformats.org/wordprocessingml/2006/main')

        $footnoteRefs = Get-PositiveIds $document '//w:footnoteReference' $ns
        $endnoteRefs = Get-PositiveIds $document '//w:endnoteReference' $ns
        $footnotesText = Get-EntryText $archive 'word/footnotes.xml'
        $endnotesText = Get-EntryText $archive 'word/endnotes.xml'
        $footnoteDefs = [System.Collections.Generic.HashSet[int]]::new()

        if ($footnotesText) {
            [xml]$footnotes = $footnotesText
            $footNs = [System.Xml.XmlNamespaceManager]::new($footnotes.NameTable)
            $footNs.AddNamespace('w', 'http://schemas.openxmlformats.org/wordprocessingml/2006/main')
            $footnoteDefs = Get-PositiveIds $footnotes '//w:footnote' $footNs
        }

        foreach ($id in $footnoteRefs) {
            if (-not $footnoteDefs.Contains($id)) { $errors.Add("正文脚注引用 $id 没有对应脚注。") }
        }
        foreach ($id in $footnoteDefs) {
            if (-not $footnoteRefs.Contains($id)) { $errors.Add("脚注 $id 没有正文引用。") }
        }

        if ($endnoteRefs.Count -gt 0 -or $endnotesText) {
            $errors.Add('发现尾注引用或 word/endnotes.xml；本流程只允许原位 Word 脚注。')
        }

        if ($ExpectedFootnotes -ge 0 -and $footnoteRefs.Count -ne $ExpectedFootnotes) {
            $errors.Add("脚注数为 $($footnoteRefs.Count)，预期为 $ExpectedFootnotes。")
        }

        $plainText = ($document.SelectNodes('//w:t', $ns) | ForEach-Object { $_.'#text' }) -join ''
        $placeholderPattern = '【(?:原文无法可靠识别|待译|待补|脚注待处理)[^】]*】|\[(?:TODO|NOTE_PENDING|FOOTNOTE_PENDING)[:_\-\w]*\]'
        $placeholderMatches = [regex]::Matches($plainText, $placeholderPattern)
        if ($placeholderMatches.Count -gt 0) {
            $warnings.Add("发现 $($placeholderMatches.Count) 个未解决标记。")
        }

        $headingCount = $document.SelectNodes('//w:pStyle[starts-with(@w:val,"Heading") or starts-with(@w:val,"标题")]', $ns).Count
        if ($headingCount -eq 0) { $warnings.Add('未发现 Word Heading/标题样式，目录可能无法刷新。') }

        $imageCount = @($archive.Entries | Where-Object { $_.FullName -like 'word/media/*' }).Count
        if ($RequireImages -and $imageCount -eq 0) { $errors.Add('要求保留图片，但 DOCX 中没有 word/media 文件。') }

        $hanCount = [regex]::Matches($plainText, '[\p{IsCJKUnifiedIdeographs}]').Count
        $latinWordCount = [regex]::Matches($plainText, '\b[A-Za-z]{2,}\b').Count
        $effectiveEdition = $Edition
        if ($effectiveEdition -eq 'auto') {
            $effectiveEdition = if ([System.IO.Path]::GetFileName($resolved) -match '中英|双语|bilingual') { 'bilingual' } else { 'zh' }
        }
        if ($hanCount -lt 100) { $errors.Add('中文字符过少，文件可能不是完整中文译稿。') }
        if ($effectiveEdition -eq 'bilingual' -and $latinWordCount -lt 100) {
            $errors.Add('中英对照版的拉丁字母词数过少，可能缺少完整源文。')
        }

        $status = if ($errors.Count -eq 0) { 'PASS' } else { 'FAIL' }
        if ($status -eq 'FAIL') { $overallFailure = $true }
        Write-Output "[$status] $resolved"
        Write-Output "  edition=$effectiveEdition headings=$headingCount footnotes=$($footnoteRefs.Count) images=$imageCount han=$hanCount latinWords=$latinWordCount"
        foreach ($message in $errors) { Write-Output "  ERROR: $message" }
        foreach ($message in $warnings) { Write-Output "  WARN:  $message" }
    }
    finally {
        $archive.Dispose()
    }
}

if ($overallFailure) { exit 1 }
