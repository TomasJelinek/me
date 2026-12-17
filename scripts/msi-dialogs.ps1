<#
.SYNOPSIS
Windows Installer's dialogs, read and pressed through their windows.

.DESCRIPTION
Dot-sourced by msi-ui-install.ps1 and by its test (scripts/tests/test_msi_install_test.py).
UI Automation of Windows PowerShell shows every control of a Windows Installer dialog as
a pane: no radio button, button or text type, and no Invoke or SelectionItem pattern. So
a control is found here by its window instead: the shown child windows of the process's
shown top-level windows, by kind (radio, button, checkbox, text: the window class and
button style) and by text without the & of an access key. A control is pressed with the
notification that a click sends to its parent (WM_COMMAND with BN_CLICKED), which
Windows Installer handles as the click: it sets a radio button group's property, applies
the dialog's control conditions and runs a button's control events. Only a shown,
enabled control is pressed, as with the mouse.
Windows PowerShell 5.1 or PowerShell 7.
#>
if (-not ('MidnightMsiTest.Dialogs' -as [type])) {
  Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace MidnightMsiTest {
  public sealed class DialogControl {
    public IntPtr Dialog;
    public IntPtr Handle;
    public string Kind;
    public string Text;
    public bool Enabled;
    public override string ToString() {
      return Kind + " '" + Text + "'" + (Enabled ? "" : " (disabled)");
    }
  }

  public static class Dialogs {
    const uint WM_GETTEXT = 0x000D, WM_GETTEXTLENGTH = 0x000E, WM_COMMAND = 0x0111;
    const uint BM_GETCHECK = 0x00F0, SMTO_ABORTIFHUNG = 0x0002, TIMEOUT = 2000;
    delegate bool EnumProc(IntPtr window, IntPtr parameter);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr parameter);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc proc, IntPtr parameter);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetClassName(IntPtr window, StringBuilder name, int size);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongW")] static extern int GetWindowLong(IntPtr window, int index);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr window);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr window);
    [DllImport("user32.dll", SetLastError = true)]
    static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageTimeout(IntPtr window, uint message, IntPtr wParam, StringBuilder lParam,
                                            uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessageTimeout(IntPtr window, uint message, IntPtr wParam, IntPtr lParam,
                                            uint flags, uint timeout, out IntPtr result);

    static List<IntPtr> TopLevel(int processId) {
      var windows = new List<IntPtr>();
      EnumWindows(delegate (IntPtr window, IntPtr parameter) {
        uint owner;
        GetWindowThreadProcessId(window, out owner);
        if (owner == (uint)processId && IsWindowVisible(window)) windows.Add(window);
        return true;
      }, IntPtr.Zero);
      return windows;
    }

    static string ClassOf(IntPtr window) {
      var name = new StringBuilder(256);
      GetClassName(window, name, name.Capacity);
      return name.ToString();
    }

    // WM_GETTEXT: GetWindowText does not read a control of another process.
    static string TextOf(IntPtr window) {
      IntPtr length;
      if (SendMessageTimeout(window, WM_GETTEXTLENGTH, IntPtr.Zero, IntPtr.Zero, SMTO_ABORTIFHUNG, TIMEOUT,
                             out length) == IntPtr.Zero) return "";
      var text = new StringBuilder(length.ToInt32() + 1);
      IntPtr copied;
      if (SendMessageTimeout(window, WM_GETTEXT, (IntPtr)text.Capacity, text, SMTO_ABORTIFHUNG, TIMEOUT,
                             out copied) == IntPtr.Zero) return "";
      return text.ToString().Replace("&&", "\u0001").Replace("&", "").Replace("\u0001", "&");
    }

    // The kind of a control: radio, button, checkbox, group or text, else its class.
    static string KindOf(IntPtr window) {
      string name = ClassOf(window);
      if (name.Equals("Static", StringComparison.OrdinalIgnoreCase)) return "text";
      if (!name.Equals("Button", StringComparison.OrdinalIgnoreCase)) return name;
      switch (GetWindowLong(window, -16) & 0xF) {  // GWL_STYLE, BS_TYPEMASK
        case 0: case 1: return "button";           // BS_PUSHBUTTON, BS_DEFPUSHBUTTON
        case 2: case 3: case 5: case 6: return "checkbox";
        case 4: case 9: return "radio";            // BS_RADIOBUTTON, BS_AUTORADIOBUTTON
        case 7: return "group";
        default: return "owner-drawn";             // a radio button group without a border
      }
    }

    // The shown controls of the process's shown top-level windows, in window order.
    public static List<DialogControl> Controls(int processId) {
      var controls = new List<DialogControl>();
      foreach (IntPtr dialog in TopLevel(processId)) {
        var children = new List<IntPtr>();
        EnumChildWindows(dialog, delegate (IntPtr window, IntPtr parameter) {
          children.Add(window);
          return true;
        }, IntPtr.Zero);
        foreach (IntPtr window in children) {
          if (!IsWindowVisible(window)) continue;
          var control = new DialogControl();
          control.Dialog = dialog;
          control.Handle = window;
          control.Kind = KindOf(window);
          control.Text = TextOf(window);
          control.Enabled = IsWindowEnabled(window);
          controls.Add(control);
        }
      }
      return controls;
    }

    public static List<string> Texts(IntPtr dialog) {
      var texts = new List<string>();
      EnumChildWindows(dialog, delegate (IntPtr window, IntPtr parameter) {
        if (IsWindowVisible(window)) {
          string text = TextOf(window);
          if (text.Length > 0) texts.Add(text);
        }
        return true;
      }, IntPtr.Zero);
      return texts;
    }

    public static bool IsChecked(DialogControl control) {
      IntPtr state;
      return SendMessageTimeout(control.Handle, BM_GETCHECK, IntPtr.Zero, IntPtr.Zero, SMTO_ABORTIFHUNG, TIMEOUT,
                                out state) != IntPtr.Zero && state.ToInt64() == 1;  // BST_CHECKED
    }

    // What a click sends: BN_CLICKED (0) in WM_COMMAND to the control's parent.
    public static void Press(DialogControl control) {
      if (!IsWindowVisible(control.Handle) || !IsWindowEnabled(control.Handle))
        throw new InvalidOperationException("Cannot press " + control + ": it is not shown and enabled");
      int id = GetDlgCtrlID(control.Handle) & 0xFFFF;
      if (!PostMessage(GetParent(control.Handle), WM_COMMAND, (IntPtr)id, control.Handle))
        throw new InvalidOperationException("Cannot press " + control + ": error " + Marshal.GetLastWin32Error());
    }

    // Every shown Windows Installer dialog of any process, for a report of what was shown.
    public static List<string> AllDialogs() {
      var dialogs = new List<string>();
      EnumWindows(delegate (IntPtr window, IntPtr parameter) {
        if (IsWindowVisible(window) && ClassOf(window).StartsWith("MsiDialog", StringComparison.Ordinal)) {
          uint owner;
          GetWindowThreadProcessId(window, out owner);
          dialogs.Add("process " + owner + ": '" + TextOf(window) + "'");
        }
        return true;
      }, IntPtr.Zero);
      return dialogs;
    }
  }
}
'@
}

# The first shown control of the process's dialogs of that kind whose text matches, enabled
# ones unless -Enabled $false; $null when there is none.
function Get-DialogControl([int]$ProcessId, [string]$Kind, [string]$Pattern, [bool]$Enabled = $true) {
  foreach ($control in [MidnightMsiTest.Dialogs]::Controls($ProcessId)) {
    if ($control.Kind -eq $Kind -and $control.Text -match $Pattern -and $control.Enabled -eq $Enabled) {
      return $control
    }
  }
  $null
}

# What the process's dialogs show (one line), and the Windows Installer dialogs of other
# processes, for the message of a control that did not appear.
function Get-DialogReport([int]$ProcessId) {
  $shown = @([MidnightMsiTest.Dialogs]::Controls($ProcessId) | ForEach-Object { "$_" })
  $others = @([MidnightMsiTest.Dialogs]::AllDialogs() | Where-Object { $_ -notlike "process ${ProcessId}:*" })
  $report = if ($shown) { 'shown: ' + ($shown -join ', ') } else { 'no dialog of the process is shown' }
  if ($others) { $report += '; Windows Installer dialogs of other processes: ' + ($others -join ', ') }
  $report
}

# Waits for Get-DialogControl to find an enabled control, while the process runs.
function Wait-DialogControl([System.Diagnostics.Process]$Process, [string]$Kind, [string]$Pattern,
                            [int]$TimeoutSeconds) {
  $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
  while ($true) {
    if ($Process.HasExited) { throw "The process ended with $($Process.ExitCode) before $Kind '$Pattern' appeared" }
    $found = Get-DialogControl $Process.Id $Kind $Pattern
    if ($found) { return $found }
    if ((Get-Date) -ge $deadline) {
      throw "$Kind '$Pattern' did not appear within $TimeoutSeconds seconds ($(Get-DialogReport $Process.Id))"
    }
    Start-Sleep -Milliseconds 250
  }
}

# Waits until a pressed radio button is checked: Windows Installer handles the press later.
function Wait-DialogChecked([MidnightMsiTest.DialogControl]$Control, [int]$TimeoutSeconds = 10) {
  $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
  while (-not [MidnightMsiTest.Dialogs]::IsChecked($Control)) {
    if ((Get-Date) -ge $deadline) { throw "$Control is not selected after it was pressed" }
    Start-Sleep -Milliseconds 100
  }
}
