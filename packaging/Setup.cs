using System;
using System.Globalization;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Windows.Forms;

internal static class Setup
{
    [DllImport("msi.dll")]
    private static extern uint MsiSetInternalUI(uint level, IntPtr owner);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiInstallProduct(string packagePath, string properties);

    [STAThread]
    private static int Main()
    {
        const string title = "Maker";
        bool korean = CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "ko";
        string prompt = korean ? "현재 Windows 사용자 계정에 Maker를 설치할까요?"
            : "Install Maker for your Windows account?";
        if (MessageBox.Show(prompt, title, MessageBoxButtons.OKCancel,
                MessageBoxIcon.Question) != DialogResult.OK)
            return 1602;

        string directory = Path.Combine(Path.GetTempPath(), "MakerSetup-" + Guid.NewGuid());
        string path = Path.Combine(directory, "Maker.msi");
        try
        {
            Directory.CreateDirectory(directory);
            using (Stream source = Assembly.GetExecutingAssembly().GetManifestResourceStream("Maker.msi"))
            using (Stream destination = new FileStream(path, FileMode.CreateNew))
                source.CopyTo(destination);

            const uint basicUi = 3;
            MsiSetInternalUI(basicUi, IntPtr.Zero);
            uint result = MsiInstallProduct(path, "REBOOT=ReallySuppress");
            if (result == 0 || result == 3010)
            {
                string complete = korean ? "Maker 설치가 완료되었습니다. 시작 메뉴에서 열 수 있습니다."
                    : "Maker is installed. You can open it from the Start menu.";
                string restart = korean ? "\n설치를 마치려면 Windows를 다시 시작하세요."
                    : "\nRestart Windows to finish installation.";
                MessageBox.Show(result == 3010 ? complete + restart : complete,
                    title, MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
            return (int)result;
        }
        catch (Exception error)
        {
            string message = korean ? "설치 파일을 열 수 없습니다." : "Could not open the installer.";
            MessageBox.Show(message + "\n" + error.Message, title,
                MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        }
        finally
        {
            try
            {
                File.Delete(path);
                if (Directory.Exists(directory))
                    Directory.Delete(directory);
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }
    }
}
