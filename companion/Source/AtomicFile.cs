using System;
using System.IO;
using System.Text;
using System.Threading;

namespace RimWorldModManagerCompanion
{
    /// <summary>
    /// Writes a file for the manager in one go: it reads either the old file or the new one,
    /// never half of one, and there is no moment without any.
    /// </summary>
    internal static class AtomicFile
    {
        private const int Attempts = 4;

        public static void Write(string path, string text)
        {
            string tmp = path + ".tmp";
            try
            {
                File.WriteAllText(tmp, text, new UTF8Encoding(false));
                Put(tmp, path);
            }
            catch (Exception)
            {
                // The old file stays.
                try { File.Delete(tmp); } catch (Exception) { }
                throw;
            }
        }

        private static void Put(string tmp, string path)
        {
            for (int attempt = 1; ; attempt++)
            {
                try
                {
                    if (File.Exists(path)) File.Replace(tmp, path, null);
                    else File.Move(tmp, path);
                    return;
                }
                // Somebody (the manager, an antivirus) has the file open: in a moment.
                catch (Exception e) when (attempt < Attempts && (e is IOException || e is UnauthorizedAccessException))
                {
                    Thread.Sleep(25);
                }
            }
        }
    }
}
