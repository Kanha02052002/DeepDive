# Hears requests with the offline recogniser built into Windows. Nothing is saved or sent anywhere.
# One JSON request per stdin line, one JSON reply per stdout line: prepare, start, stop, once.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
Add-Type -AssemblyName System.Speech
Add-Type -ReferencedAssemblies System.Speech @'
using System; using System.Collections.Generic; using System.Globalization; using System.Threading;
using System.Speech.Recognition;
public class Ear {
  readonly SpeechRecognitionEngine e = new SpeechRecognitionEngine(new CultureInfo("en-US"));
  readonly List<string> heard = new List<string>();
  readonly ManualResetEvent done = new ManualResetEvent(true);
  bool file;
  public double Confidence;
  public Ear() {
    e.EndSilenceTimeout = TimeSpan.FromMilliseconds(600);
    e.SpeechRecognized += delegate(object s, SpeechRecognizedEventArgs a) { Add(a.Result); };
    e.RecognizeCompleted += delegate { done.Set(); };
  }
  void Add(RecognitionResult r) {
    if (r == null) return;
    lock (heard) { heard.Add(r.Text); Confidence = Math.Min(Confidence, r.Confidence); }
  }
  void Load(string[] verbs, string[] rest, bool dictation) {
    var b = new GrammarBuilder(); b.Culture = e.RecognizerInfo.Culture; b.Append(new Choices(verbs));
    if (dictation) b.AppendDictation(); else if (rest != null) b.Append(new Choices(rest));
    e.LoadGrammar(new Grammar(b));
  }
  // Knowing what is on screen makes short commands far easier to hear than free dictation.
  public void Prepare(string[] names, string[] apps) {
    e.UnloadAllGrammars();
    if (names.Length > 0) Load(new[] {"click", "press", "select", "click the", "open the", "right click", "double click"}, names, false);
    if (apps.Length > 0) Load(new[] {"open", "launch", "start", "switch to"}, apps, false);
    Load(new[] {"scroll up", "scroll down", "page up", "page down", "again", "a little more", "next tab", "previous tab", "zoom in",
      "zoom out", "undo", "go back", "go forward", "press enter", "press tab", "press escape", "press control s", "press control a"}, null, false);
    Load(new[] {"type", "write", "search for"}, null, true);
    var free = new DictationGrammar(); free.Weight = 0.3f; e.LoadGrammar(free);
  }
  void Open(string wav) {
    lock (heard) { heard.Clear(); Confidence = 1; }
    file = wav != "";
    if (file) e.SetInputToWaveFile(wav); else e.SetInputToDefaultAudioDevice();
  }
  string Close() {
    e.SetInputToNull();
    lock (heard) return string.Join(", ", heard.ToArray());
  }
  public void Start(string wav) { Open(wav); done.Reset(); e.RecognizeAsync(RecognizeMode.Multiple); }
  public string Stop() {
    if (!file) e.RecognizeAsyncStop();
    if (!done.WaitOne(file ? 8000 : 2000)) { e.RecognizeAsyncCancel(); done.WaitOne(1000); }
    return Close();
  }
  public string Once(string wav) {
    Open(wav);
    var r = e.Recognize(TimeSpan.FromSeconds(8));
    lock (heard) if (heard.Count == 0) Add(r);
    return Close();
  }
}
'@
$ear = New-Object Ear
while ($null -ne ($line = [Console]::In.ReadLine())) {
  $reply = @{ ok = $true }
  try {
    $q = $line | ConvertFrom-Json
    $reply.n = $q.n
    switch ($q.op) {
      'prepare' { $ear.Prepare([string[]]@($q.names), [string[]]@($q.apps)) }
      'start' { $ear.Start([string]$q.wav) }
      'stop' { $reply.text = $ear.Stop(); $reply.confidence = [math]::Round($ear.Confidence, 3) }
      'once' { $reply.text = $ear.Once([string]$q.wav); $reply.confidence = [math]::Round($ear.Confidence, 3) }
      default { throw "unknown op: $($q.op)" }
    }
  } catch { $reply.ok = $false; $reply.error = [string]$_.Exception.GetBaseException().Message }
  [Console]::Out.WriteLine(($reply | ConvertTo-Json -Compress))
  [Console]::Out.Flush()
}
