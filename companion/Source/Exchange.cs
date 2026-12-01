using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.CompilerServices;
using Verse;

namespace RimWorldModManagerCompanion
{
    /// <summary>
    /// The folder the mod and RimWorld Mod Manager exchange files in. It is inside the game's
    /// data folder (where Config and Saves are), which the manager knows on every system. What
    /// .NET calls LocalApplicationData is only the second choice: under Proton it is inside the
    /// prefix, in a Flatpak or Snap inside the sandbox, and on macOS Mono and .NET disagree.
    /// </summary>
    internal static class Exchange
    {
        /// <summary>Known to the manager: keep it.</summary>
        private const string FolderName = "RimWorldModManager";

        /// <summary>The folders, the preferred one first. Asking makes none of them.</summary>
        public static List<string> Folders()
        {
            var folders = new List<string>();
            Add(folders, SaveData);
            Add(folders, LocalData);
            return folders;
        }

        /// <summary>Writes a file into the first of the folders that takes it.</summary>
        public static void Write(string file, string text)
        {
            Exception failure = null;
            foreach (string folder in Folders())
            {
                try
                {
                    Directory.CreateDirectory(folder);
                    AtomicFile.Write(Path.Combine(folder, file), text);
                    return;
                }
                catch (Exception e)
                {
                    failure = e;
                }
            }
            throw new IOException("No folder to write " + file + " into: " + failure?.Message, failure);
        }

        private static void Add(List<string> folders, Func<string> parent)
        {
            try
            {
                string path = parent();
                if (string.IsNullOrEmpty(path)) return;
                path = Path.Combine(path, FolderName);
                if (!folders.Contains(path)) folders.Add(path);
            }
            catch (Exception)
            {
                // A folder this system (or this build of the game) doesn't have.
            }
        }

        // Methods of their own, never inlined: a game member missing in some build fails here,
        // inside the try, and not in the caller.
        [MethodImpl(MethodImplOptions.NoInlining)]
        private static string SaveData() => GenFilePaths.SaveDataFolderPath;

        // DoNotVerify: otherwise .NET answers "" on Linux while the folder doesn't exist yet.
        [MethodImpl(MethodImplOptions.NoInlining)]
        private static string LocalData() =>
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData, Environment.SpecialFolderOption.DoNotVerify);
    }
}
