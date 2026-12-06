using System;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.System32)]

internal static class Setup
{
    private enum PackageState
    {
        NewInstall,
        Update,
        AlreadyInstalled,
        NewerInstalled
    }

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiOpenPackageEx(string packagePath, uint options, out uint session);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiGetProperty(uint session, string property, StringBuilder value, ref uint length);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern int MsiQueryProductState(string productCode);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiDoAction(uint session, string action);

    [DllImport("msi.dll")]
    private static extern uint MsiCloseHandle(uint handle);

    [DllImport("msi.dll")]
    private static extern uint MsiSetInternalUI(uint level, IntPtr owner);

    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    private static extern uint MsiInstallProduct(string packagePath, string properties);

    private static void CheckMsi(uint result)
    {
        if (result != 0)
            throw new Win32Exception((int)result);
    }

    private static string GetProperty(uint session, string property)
    {
        var value = new StringBuilder(64);
        uint length = (uint)value.Capacity;
        uint result = MsiGetProperty(session, property, value, ref length);
        const uint moreData = 234;
        if (result == moreData)
        {
            length += 1;
            value.Capacity = (int)length;
            result = MsiGetProperty(session, property, value, ref length);
        }
        CheckMsi(result);
        return value.ToString();
    }

    private static PackageState InspectPackage(string path, out string version)
    {
        const uint noUi = 2;
        MsiSetInternalUI(noUi, IntPtr.Zero);
        // A same-version rebuild can have a different MSI package code.
        const uint ignoreMachineStateOnOpen = 1;
        uint session;
        CheckMsi(MsiOpenPackageEx(path, ignoreMachineStateOnOpen, out session));
        try
        {
            version = GetProperty(session, "ProductVersion");
            const int installedForCurrentUser = 5;
            if (MsiQueryProductState(GetProperty(session, "ProductCode")) == installedForCurrentUser)
                return PackageState.AlreadyInstalled;

            CheckMsi(MsiDoAction(session, "FindRelatedProducts"));
            if (GetProperty(session, "NEWERMAKER").Length != 0)
                return PackageState.NewerInstalled;

            return GetProperty(session, "OLDERMAKER").Length != 0
                ? PackageState.Update : PackageState.NewInstall;
        }
        finally
        {
            MsiCloseHandle(session);
        }
    }

    [STAThread]
    private static int Main()
    {
        const string title = "Maker";
        bool korean = CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "ko";
        string directory = Path.Combine(Path.GetTempPath(), "MakerSetup-" + Guid.NewGuid());
        string path = Path.Combine(directory, "Maker.msi");
        try
        {
            Directory.CreateDirectory(directory);
            using (Stream source = Assembly.GetExecutingAssembly().GetManifestResourceStream("Maker.msi"))
            using (Stream destination = new FileStream(path, FileMode.CreateNew))
                source.CopyTo(destination);

            Application.OleRequired();
            string version;
            PackageState state = InspectPackage(path, out version);
            if (state == PackageState.AlreadyInstalled)
            {
                string notice = korean ? "Maker " + version + " 버전이 이미 설치되어 있습니다."
                    : "Maker " + version + " is already installed.";
                MessageBox.Show(notice, title, MessageBoxButtons.OK, MessageBoxIcon.Information);
                return 0;
            }
            if (state == PackageState.NewerInstalled)
            {
                string notice = korean ? "더 최신 버전의 Maker가 이미 설치되어 있습니다."
                    : "A newer version of Maker is already installed.";
                MessageBox.Show(notice, title, MessageBoxButtons.OK, MessageBoxIcon.Information);
                return 1638;
            }

            bool updating = state == PackageState.Update;
            string prompt;
            if (updating)
                prompt = korean ? "Maker를 " + version + " 버전으로 업데이트할까요?\n열린 파일을 저장하고 Maker를 닫은 뒤 계속하세요."
                    : "Update Maker to " + version + "?\nSave your work and close Maker before continuing.";
            else
                prompt = korean ? "현재 Windows 사용자 계정에 Maker " + version + " 버전을 설치할까요?"
                    : "Install Maker " + version + " for your Windows account?";
            if (MessageBox.Show(prompt, title, MessageBoxButtons.OKCancel,
                    MessageBoxIcon.Question) != DialogResult.OK)
                return 1602;

            const uint basicUi = 3;
            MsiSetInternalUI(basicUi, IntPtr.Zero);
            uint result = MsiInstallProduct(path, "REBOOT=ReallySuppress");
            if (result == 0 || result == 3010)
            {
                string complete = updating
                    ? (korean ? "Maker 업데이트가 완료되었습니다." : "Maker has been updated.")
                    : (korean ? "Maker 설치가 완료되었습니다." : "Maker has been installed.");
                string next = result == 3010
                    ? (korean ? "변경 사항을 적용하려면 Windows를 다시 시작하세요." : "Restart Windows to apply the changes.")
                    : (korean ? "시작 메뉴에서 Maker를 열 수 있습니다." : "You can open Maker from the Start menu.");
                MessageBox.Show(complete + "\n" + next,
                    title, MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
            return (int)result;
        }
        catch (Exception error)
        {
            string message = korean ? "Maker 설치 프로그램을 실행할 수 없습니다." : "Could not run Maker Setup.";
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
