// Framework-only helpers, compatible with the C# compiler in Windows PowerShell 5.1.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;

namespace HarborDock.FieldSheetV1
{
    public static class Json
    {
        public const int MaxBytes = 16384;
        public static object Parse(string text)
        {
            if (text == null || new UTF8Encoding(false, true).GetByteCount(text) > MaxBytes)
                throw new FormatException("FIELD_JSON_SIZE");
            return new Parser(text).Read();
        }
        public static object ReadFile(string path)
        {
            using (var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                if (file.Length < 1 || file.Length > MaxBytes) throw new FormatException("FIELD_JSON_SIZE");
                var data = new byte[(int)file.Length];
                int offset = 0;
                while (offset < data.Length)
                {
                    int got = file.Read(data, offset, data.Length - offset);
                    if (got == 0) throw new FormatException("FIELD_JSON_READ");
                    offset += got;
                }
                int bom = data.Length >= 3 && data[0] == 239 && data[1] == 187 && data[2] == 191 ? 3 : 0;
                return Parse(new UTF8Encoding(false, true).GetString(data, bom, data.Length - bom));
            }
        }
        public static void WriteNew(string path, string text)
        {
            var data = new UTF8Encoding(false, true).GetBytes(text + "\n");
            if (data.Length > MaxBytes) throw new FormatException("FIELD_JSON_SIZE");
            // Same-directory rename publishes a complete new file. Move never replaces a destination.
            string temporary = Path.Combine(Path.GetDirectoryName(path), ".field-sheet-" + Guid.NewGuid().ToString("N") + ".tmp");
            bool own = false;
            try
            {
                using (var file = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None,
                                                 4096, FileOptions.WriteThrough))
                {
                    own = true;
                    file.Write(data, 0, data.Length);
                    file.Flush(true);
                }
                File.Move(temporary, path);
                own = false;
            }
            finally { if (own) File.Delete(temporary); }
        }

        private sealed class Parser
        {
            private readonly string text;
            private int at, nodes;
            internal Parser(string source) { text = source; }
            private void Bad() { throw new FormatException("FIELD_JSON_INVALID"); }
            private void Space() { while (at < text.Length && " \r\n\t".IndexOf(text[at]) >= 0) at++; }
            private char Take() { if (at == text.Length) Bad(); return text[at++]; }
            private bool Eat(char value) { Space(); if (at < text.Length && text[at] == value) { at++; return true; } return false; }
            internal object Read() { object value = Value(0); Space(); if (at != text.Length) Bad(); return value; }
            private object Value(int depth)
            {
                if (depth > 12 || ++nodes > 512) Bad();
                Space(); if (at >= text.Length) Bad();
                char c = text[at];
                if (c == '{')
                {
                    at++;
                    var result = new Dictionary<string, object>(StringComparer.Ordinal);
                    if (Eat('}')) return result;
                    do
                    {
                        Space(); string key = String();
                        if (result.ContainsKey(key) || !Eat(':')) Bad();
                        result.Add(key, Value(depth + 1));
                        if (Eat('}')) return result;
                    } while (Eat(','));
                    Bad();
                }
                if (c == '[')
                {
                    at++; var result = new List<object>();
                    if (Eat(']')) return result;
                    do { result.Add(Value(depth + 1)); if (Eat(']')) return result; } while (Eat(','));
                    Bad();
                }
                if (c == '"') return String();
                foreach (string token in new[] { "true", "false", "null" })
                    if (at + token.Length <= text.Length && System.String.CompareOrdinal(text, at, token, 0, token.Length) == 0)
                    { at += token.Length; if (token == "null") return null; return token == "true"; }
                return Number();
            }
            private int Hex()
            {
                int result = 0;
                for (int n = 0; n < 4; n++)
                {
                    char c = Take(); int value = c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1;
                    if (value < 0) Bad(); result = result * 16 + value;
                }
                return result;
            }
            private string String()
            {
                if (Take() != '"') Bad(); var result = new StringBuilder();
                while (true)
                {
                    char c = Take(); if (c == '"') break;
                    if (c < 32) Bad();
                    if (c == '\\')
                    {
                        c = Take();
                        switch (c)
                        {
                            case '"': case '\\': case '/': break;
                            case 'b': c = '\b'; break; case 'f': c = '\f'; break;
                            case 'n': c = '\n'; break; case 'r': c = '\r'; break; case 't': c = '\t'; break;
                            case 'u': c = (char)Hex(); break;
                            default: Bad(); break;
                        }
                    }
                    result.Append(c); if (result.Length > 256) Bad();
                }
                string value = result.ToString();
                for (int n = 0; n < value.Length; n++)
                {
                    if (Char.IsHighSurrogate(value[n])) { if (++n >= value.Length || !Char.IsLowSurrogate(value[n])) Bad(); }
                    else if (Char.IsLowSurrogate(value[n])) Bad();
                }
                return value;
            }
            private object Number()
            {
                int start = at; bool real = false;
                if (at < text.Length && text[at] == '-') at++;
                if (at >= text.Length || text[at] < '0' || text[at] > '9') Bad();
                if (text[at] == '0') at++;
                else while (at < text.Length && text[at] >= '0' && text[at] <= '9') at++;
                if (at < text.Length && text[at] == '.')
                {
                    real = true; at++; int digits = at;
                    while (at < text.Length && text[at] >= '0' && text[at] <= '9') at++;
                    if (digits == at) Bad();
                }
                if (at < text.Length && (text[at] == 'e' || text[at] == 'E'))
                {
                    real = true; at++;
                    if (at < text.Length && (text[at] == '+' || text[at] == '-')) at++;
                    int digits = at;
                    while (at < text.Length && text[at] >= '0' && text[at] <= '9') at++;
                    if (digits == at) Bad();
                }
                string token = text.Substring(start, at - start);
                long integer; double number;
                if (!real && Int64.TryParse(token, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out integer)) return integer;
                if (real && Double.TryParse(token, NumberStyles.Float, CultureInfo.InvariantCulture, out number) && !Double.IsNaN(number) && !Double.IsInfinity(number)) return number;
                Bad(); return null;
            }
        }
    }

    public sealed class VerifiedExecutable : IDisposable
    {
        private FileStream file;
        public string Sha256 { get; private set; }
        public long Bytes { get; private set; }
        public VerifiedExecutable(string path, string expected)
        {
            try
            {
                // Keep the verified bytes immutable through publication of the field sheet.
                file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
                if (file.Length < 1 || file.Length > 268435456) throw new InvalidOperationException("FIELD_EXE_SIZE");
                Bytes = file.Length;
                using (var sha = SHA256.Create()) Sha256 = BitConverter.ToString(sha.ComputeHash(file)).Replace("-", "").ToLowerInvariant();
                if (Sha256 != expected) throw new InvalidOperationException("FIELD_EXE_MISMATCH");
            }
            catch { Dispose(); throw; }
        }
        public void Dispose() { if (file != null) { file.Dispose(); file = null; } }
    }

    public static class Host
    {
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct Version
        {
            public uint Size, Major, Minor, Build, Platform;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string ServicePack;
            public ushort ServicePackMajor, ServicePackMinor, Suite;
            public byte ProductType, Reserved;
        }
        [StructLayout(LayoutKind.Sequential)]
        private struct SystemInfo
        {
            public ushort Architecture, Reserved;
            public uint PageSize;
            public IntPtr Minimum, Maximum;
            public UIntPtr Mask;
            public uint Processors, ProcessorType, Allocation;
            public ushort Level, Revision;
        }
        [DllImport("ntdll.dll", CharSet = CharSet.Unicode)] private static extern int RtlGetVersion(ref Version version);
        [DllImport("kernel32.dll")] private static extern void GetNativeSystemInfo(out SystemInfo info);
        public static Dictionary<string, object> Read(string sha)
        {
            var version = new Version(); version.Size = (uint)Marshal.SizeOf(typeof(Version));
            if (RtlGetVersion(ref version) != 0 || version.ProductType != 1 || version.Major != 10 || version.Build < 10240 || version.Build > 99999)
                throw new InvalidOperationException("FIELD_UNSUPPORTED_HOST");
            SystemInfo info; GetNativeSystemInfo(out info);
            string architecture = info.Architecture == 9 ? "x64" : info.Architecture == 12 ? "arm64" : info.Architecture == 0 ? "x86" : null;
            if (architecture == null) throw new InvalidOperationException("FIELD_UNSUPPORTED_HOST");
            return new Dictionary<string, object>(StringComparer.Ordinal) {
                {"actual_exe_sha256", sha}, {"windows_client", version.Build >= 22000 ? "Windows 11" : "Windows 10"},
                {"build", (long)version.Build}, {"architecture", architecture},
                {"observed_on", DateTime.Now.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture)} };
        }
    }
}
