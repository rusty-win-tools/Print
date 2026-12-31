using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly Grid devices = new() { ColumnSpacing = 16 };
    private readonly ListView printerList = new() { SelectionMode = ListViewSelectionMode.Single };
    private readonly TextBox findPrinter = new() { Header = "Installed printers", PlaceholderText = "Search name, port or driver" };
    private readonly TextBlock listStatus = Note("No printers queried.");
    private readonly TextBlock selectedName = Heading("Choose a printer");
    private readonly TextBlock selectedInfo = Note("");
    private readonly TextBlock queueStatus = Note("");
    private readonly ListView jobs = new() { MaxHeight = 284, SelectionMode = ListViewSelectionMode.Single };
    private readonly TextBlock jobInfo = Note("");
    private readonly StackPanel printerActions = new() { Spacing = 8, Orientation = Orientation.Horizontal };
    private readonly StackPanel jobActions = new() { Spacing = 8, Orientation = Orientation.Horizontal };
    private readonly ToggleSwitch liveRefresh = new()
    {
        Header = "Refresh every 10 seconds", IsEnabled = false, OnContent = "Live", OffContent = "Manual"
    };
    private readonly DispatcherTimer refreshClock = new() { Interval = TimeSpan.FromSeconds(10) };
    private readonly ComboBox outputDevice = new()
    {
        Header = "Output printer", PlaceholderText = "Refresh to choose a printer",
        IsEnabled = false, HorizontalAlignment = HorizontalAlignment.Stretch
    };
    private JsonElement snapshot;
    private string? selectedPrinter;

    private StackPanel BuildPrinterPicker()
    {
        outputDevice.SelectionChanged += async (_, _) =>
        {
            if (occupied || outputDevice.SelectedItem is not string name || name == selectedPrinter) return;
            await GuardAsync(() => RunAsync("Reading selected queue…", async () =>
            {
                try { await ReadPrintersAsync(name); }
                finally { outputDevice.SelectedItem = selectedPrinter; }
            }));
        };
        return Column(outputDevice, printerName,
            Strip(ActionButton("Refresh printers", RefreshDevicesAsync),
                ActionButton("View queue", () => { GoTo((int)Desk.Printers); return Task.CompletedTask; })),
            Note("Refreshing or selecting a printer reads its Windows queue and may contact spool servers. PDF export works offline."));
    }

    private void BuildDeviceControls()
    {
        AutomationProperties.SetName(printerList, "Installed printers");
        AutomationProperties.SetName(jobs, "Print jobs for the active printer");
        var catalog = new Grid { RowSpacing = 10 };
        catalog.RowDefinitions.Add(new() { Height = GridLength.Auto });
        catalog.RowDefinitions.Add(new());
        catalog.RowDefinitions.Add(new() { Height = GridLength.Auto });
        catalog.RowDefinitions.Add(new() { Height = GridLength.Auto });
        Grid.SetRow(printerList, 1);
        Grid.SetRow(listStatus, 2);
        var choose = ActionButton("Use selected printer", async () =>
        {
            if (printerList.SelectedItem is not FrameworkElement { Tag: string name })
                throw new InvalidOperationException("Refresh and select a printer first.");
            await RunAsync("Reading printer queue…", () => ReadPrintersAsync(name));
        }, true);
        Grid.SetRow(choose, 3);
        catalog.Children.Add(findPrinter);
        catalog.Children.Add(printerList);
        catalog.Children.Add(listStatus);
        catalog.Children.Add(choose);
        findPrinter.TextChanged += (_, _) => FilterPrinters();
        selectedName.TextWrapping = TextWrapping.Wrap;
        selectedInfo.Text = "Refresh to list installed local and connected printers. Windows may contact network printers or spool servers. Exporting a PDF needs no printer.";
        queueStatus.Text = "Refresh to see the selected printer’s queue.";
        jobs.SelectionChanged += (_, _) => SelectJob();
        liveRefresh.Toggled += (_, _) =>
        {
            if (liveRefresh.IsOn) refreshClock.Start();
            else refreshClock.Stop();
        };
        refreshClock.Tick += async (_, _) =>
        {
            if (desk != Desk.Printers || !liveRefresh.IsOn || occupied || !AppWindow.IsVisible) return;
            await GuardAsync(RefreshDevicesAsync);
        };
        var detail = Column(Card(Column(selectedName, selectedInfo, printerActions)), Heading("Queue"),
            queueStatus, jobs, jobInfo, jobActions, liveRefresh,
            Note("Only manage authorized jobs. Queue commands can affect other users. A dash means Windows has no page count."));
        var scroll = new ScrollViewer { Padding = new(0, 0, 12, 12), Content = detail };
        devices.ColumnDefinitions.Add(new() { Width = new GridLength(296) });
        devices.ColumnDefinitions.Add(new());
        Grid.SetColumn(scroll, 1);
        devices.Children.Add(catalog);
        devices.Children.Add(scroll);
    }

    private void FilterPrinters()
    {
        if (snapshot.ValueKind != JsonValueKind.Object) return;
        printerList.Items.Clear();
        string query = findPrinter.Text.Trim();
        var all = snapshot.GetProperty("devices");
        foreach (var device in all.EnumerateArray())
        {
            string name = device.GetProperty("name").GetString() ?? "";
            string search = $"{name}\n{device.GetProperty("driver")}\n{device.GetProperty("port")}";
            if (!search.Contains(query, StringComparison.OrdinalIgnoreCase)) continue;
            string badge = device.GetProperty("default").GetBoolean() ? "Default  ·  " : "";
            var entry = Column(Label(name), Note($"{badge}{device.GetProperty("status")}  ·  {device.GetProperty("jobs")} jobs"));
            entry.Spacing = 3;
            entry.Tag = name;
            entry.Margin = new(0, 6, 0, 6);
            AutomationProperties.SetName(entry, name);
            printerList.Items.Add(entry);
            if (name == selectedPrinter) printerList.SelectedItem = entry;
        }
        listStatus.Text = all.GetArrayLength() == 0
            ? "No installed printers found."
            : $"{printerList.Items.Count} of {all.GetArrayLength()} printers";
    }

    private Task RefreshDevicesAsync() => RunAsync("Reading installed printers and queue…", () => ReadPrintersAsync(selectedPrinter));

    private async Task ReadPrintersAsync(string? name)
    {
        JsonElement? selectedJob = jobs.SelectedIndex >= 0 && name == selectedPrinter
            ? snapshot.GetProperty("jobs")[jobs.SelectedIndex] : null;
        try { snapshot = await CallAsync(new { op = "devices", name }); }
        catch
        {
            liveRefresh.IsOn = false;
            listStatus.Text = "Couldn’t refresh. Previously displayed information may be outdated.";
            throw;
        }
        selectedPrinter = snapshot.GetProperty("selected").GetString();
        outputDevice.ItemsSource = snapshot.GetProperty("devices").EnumerateArray().Select(d => d.GetProperty("name").GetString()).ToArray();
        outputDevice.SelectedItem = selectedPrinter;
        outputDevice.IsEnabled = outputDevice.Items.Count > 0;
        FilterPrinters();
        liveRefresh.IsEnabled = selectedPrinter != null;
        if (!liveRefresh.IsEnabled) liveRefresh.IsOn = false;
        printerActions.Children.Clear();
        jobs.Items.Clear();
        SelectJob();
        selectedName.Text = selectedPrinter ?? "No active printer";
        selectedInfo.Text = "Choose a printer and select Use selected printer.";
        queueStatus.Text = "No active queue.";
        printerName.Text = "Select a printer in Printers & queue to print directly.";
        if (snapshot.GetProperty("warning").GetString() is string warning) Notify(warning, InfoBarSeverity.Warning);
        if (selectedPrinter == null) return;
        var device = snapshot.GetProperty("devices").EnumerateArray().First(d => d.GetProperty("name").GetString() == selectedPrinter);
        bool paused = device.GetProperty("paused").GetBoolean();
        bool isDefault = device.GetProperty("default").GetBoolean();
        string location = device.GetProperty("location").GetString() ?? "";
        selectedInfo.Text = $"{(isDefault ? "Windows default  ·  " : "")}{device.GetProperty("status")}\n" +
            $"Driver: {device.GetProperty("driver")}\nPort: {device.GetProperty("port")}" +
            (location.Length == 0 ? "" : $"\nLocation: {location}");
        printerName.Text = $"Printer: {selectedPrinter}  ·  {device.GetProperty("status")}";
        if (!isDefault) printerActions.Children.Add(ActionButton("Set as default…", () => DeviceActionAsync("default")));
        printerActions.Children.Add(ActionButton(paused ? "Resume queue…" : "Pause queue…",
            () => DeviceActionAsync(paused ? "resume_queue" : "pause_queue")));
        foreach (var job in snapshot.GetProperty("jobs").EnumerateArray())
        {
            int pages = job.GetProperty("pages").GetInt32();
            string total = pages == 0 ? "—" : pages.ToString();
            var item = Column(Label($"#{job.GetProperty("id")}   {job.GetProperty("document")}"),
                Note($"{job.GetProperty("owner")}  ·  {job.GetProperty("status")}  ·  {job.GetProperty("printed")} / {total} pages"));
            item.Spacing = 4;
            item.Margin = new(0, 6, 0, 6);
            jobs.Items.Add(item);
            if (selectedJob is JsonElement previous && selectedPrinter == name &&
                previous.GetProperty("id").GetUInt32() == job.GetProperty("id").GetUInt32() &&
                previous.GetProperty("submitted").GetString() == job.GetProperty("submitted").GetString() &&
                previous.GetProperty("document").GetString() == job.GetProperty("document").GetString() &&
                previous.GetProperty("owner").GetString() == job.GetProperty("owner").GetString())
                jobs.SelectedIndex = jobs.Items.Count - 1;
        }
        queueStatus.Text = snapshot.GetProperty("queueError").GetString()
            ?? (jobs.Items.Count == 0 ? "Queue is empty." : $"{jobs.Items.Count} jobs. Select an entry for details.");
    }

    private void SelectJob()
    {
        jobActions.Children.Clear();
        jobInfo.Text = "";
        int index = jobs.SelectedIndex;
        if (index < 0 || snapshot.ValueKind != JsonValueKind.Object) return;
        var job = snapshot.GetProperty("jobs")[index];
        bool paused = job.GetProperty("paused").GetBoolean();
        jobInfo.Text = $"{job.GetProperty("document")}\nPosition {job.GetProperty("position")}  ·  {job.GetProperty("bytes").GetUInt32():N0} bytes\nSubmitted {job.GetProperty("submitted")}";
        jobActions.Children.Add(ActionButton(paused ? "Resume…" : "Pause…",
            () => DeviceActionAsync(paused ? "resume_job" : "pause_job", index)));
        jobActions.Children.Add(ActionButton("Restart…", () => DeviceActionAsync("restart_job", index)));
        jobActions.Children.Add(ActionButton("Cancel job…", () => DeviceActionAsync("cancel_job", index)));
    }

    private Task PrintAsync()
    {
        if (occupied) return Task.CompletedTask;
        CheckProof();
        if (selectedPrinter != null) return DeviceActionAsync("print");
        GoTo((int)Desk.Printers);
        Notify("Refresh, choose a printer, then return to the layout and select Print.");
        return Task.CompletedTask;
    }

    private Task DeviceActionAsync(string command, int? job = null) => RunAsync("Checking request…", async () =>
    {
        if (selectedPrinter == null) throw new InvalidOperationException("Choose a printer first.");
        bool sending = command == "print";
        if (sending) CheckProof();
        var request = await CallAsync(new { op = "prepare", name = selectedPrinter, command, job, revision });
        bool approved = await ConfirmAsync(request.GetProperty("title").GetString() ?? "Confirm",
            request.GetProperty("detail").GetString() ?? "", request.GetProperty("accept").GetString() ?? "Continue");
        if (!approved)
        {
            await CallAsync(new { op = "decline" });
            return;
        }
        if (sending) CheckProof();
        operation.Text = sending ? "Preparing to print…" : "Sending request to Windows…";
        var result = await CallAsync(new { op = "confirm", prompt = request.GetProperty("prompt").GetUInt64() });
        if (sending)
        {
            bool document = desk != Desk.Labels;
            await AwaitOutputAsync(result);
            if (document) layoutChanged = false;
        }
        else
        {
            Notify(result.GetProperty("message").GetString() ?? "Request sent.", InfoBarSeverity.Success);
            await ReadPrintersAsync(selectedPrinter);
        }
    });

    partial void OnPreviewClosed()
    {
        refreshClock.Stop();
        layoutClock.Stop();
        proofVersion++;
    }
}
