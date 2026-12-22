import SwiftUI

struct PowerHardwareSheet: View {
    @Bindable var session: AppSession
    @Environment(\.dismiss) private var dismiss

    private var hardware: PowerHardwareResponse? {
        get { session.featureCache.powerHardware }
        nonmutating set { session.featureCache.powerHardware = newValue }
    }
    @State private var errorMessage: String?
    @State private var isLoading = false

    var body: some View {
        NavigationStack {
            CalmScreenScroll(
                errorMessage: errorMessage,
                onRetry: { Task { await loadHardware(forceRefresh: true) } },
                onDismissError: { errorMessage = nil },
                onRefresh: { await loadHardware(forceRefresh: true) }
            ) {
                if let hardware {
                    adcCard(hardware)
                    usbPdCard(hardware)
                    usbInventoryCard(hardware)
                } else {
                    CalmLoadingCard(title: "Power & USB-C Hardware")
                }
            }
            .navigationTitle("Power & USB-C Hardware")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    if isLoading {
                        ProgressView()
                    } else {
                        Button {
                            Task { await loadHardware(forceRefresh: true) }
                        } label: {
                            Image(systemName: "arrow.clockwise")
                        }
                        .accessibilityLabel("Refresh hardware telemetry")
                    }
                }
            }
            .task { await loadHardware(forceRefresh: false) }
        }
    }

    private func adcCard(_ hardware: PowerHardwareResponse) -> some View {
        CalmCard {
            HStack {
                Text("MT6360 PMIC ADC Telemetry")
                    .font(DesignTokens.Typography.sectionHeading)
                Spacer()
                StatusPill(hardware.adc.available ? "Online" : "Unavailable", tone: hardware.adc.available ? .good : .neutral)
            }
            KeyValueRow("Device Draw", value: String(format: "%.2f W", hardware.adc.routerWatts), style: .numeric, valueColor: DesignTokens.Colors.cobaltText)
            KeyValueRow("USB-C Input (VBUS)", value: String(format: "%.2f W", hardware.adc.vbusWatts), style: .numeric)
            KeyValueRow(
                "Battery Charge Speed",
                value: hardware.adc.batteryWatts > 0
                    ? String(format: "+%.2f W", hardware.adc.batteryWatts)
                    : String(format: "%.2f W", hardware.adc.batteryWatts),
                style: .numeric
            )
            Divider()
            KeyValueRow("VBUS / VSYS / VBAT", value: "\(hardware.adc.vbusMv) / \(hardware.adc.vsysMv) / \(hardware.adc.vbatMv) mV", style: .numeric)
            KeyValueRow("IBUS / IBAT", value: "\(hardware.adc.ibusMa) mA / \(hardware.adc.ibatMa) mA", style: .numeric)
            if let tempJc = hardware.adc.tempJcC {
                KeyValueRow("PMIC Junction Temp", value: String(format: "%.1f°C", tempJc), style: .numeric)
            }
        }
        .accessibilityIdentifier("power.hardware.adc")
    }

    private func usbPdCard(_ hardware: PowerHardwareResponse) -> some View {
        CalmCard {
            HStack {
                Text("USB-C Power Delivery")
                    .font(DesignTokens.Typography.sectionHeading)
                Spacer()
                StatusPill(
                    hardware.usbPd.peReady ? "PD Ready" : "Standard USB",
                    tone: hardware.usbPd.peReady ? .good : .neutral
                )
            }

            if hardware.usbPd.underpoweredHub {
                StatusBanner(
                    hardware.usbPd.underpoweredHubReason ?? "Connected USB-C hub/charger supplies limited current; router may draw from battery under peak 5G load.",
                    tone: .warn
                )
            }

            KeyValueRow("Power / Data Role", value: "\(hardware.usbPd.powerRole.uppercased()) / \(hardware.usbPd.dataRole.uppercased())", style: .monospaced)
            KeyValueRow("Port Mode", value: hardware.usbPd.mode.uppercased(), style: .monospaced)
            if let aicr = hardware.usbPd.aicrMa {
                KeyValueRow("Input Current Limit (AICR)", value: "\(aicr) mA", style: .numeric)
            }
            KeyValueRow(
                "Max Remote Source",
                value: String(format: "%.1f W (%d mA)", hardware.usbPd.maxRemoteSrcWatts, hardware.usbPd.maxRemoteSrcMa),
                style: .numeric
            )

            if !hardware.usbPd.remoteSrcPdos.isEmpty {
                CalmDisclosureSection(
                    "Charger / Hub Source PDOs",
                    summary: "\(hardware.usbPd.remoteSrcPdos.count)",
                    defaultExpanded: false
                ) {
                    ForEach(hardware.usbPd.remoteSrcPdos) { pdo in
                        pdoRow(pdo)
                    }
                }
            }

            if !hardware.usbPd.localPdos.isEmpty {
                CalmDisclosureSection("Router Sink PDOs", summary: "\(hardware.usbPd.localPdos.count)") {
                    ForEach(hardware.usbPd.localPdos) { pdo in
                        pdoRow(pdo)
                    }
                }
            }
        }
        .accessibilityIdentifier("power.hardware.usbpd")
    }

    private func usbInventoryCard(_ hardware: PowerHardwareResponse) -> some View {
        CalmCard {
            HStack {
                Text("USB Hub & Device Inventory")
                    .font(DesignTokens.Typography.sectionHeading)
                Spacer()
                StatusPill(
                    "\(hardware.usbInventory.externalDeviceCount) ext · \(hardware.usbInventory.hubCount) hubs",
                    tone: .accent,
                    showDot: false
                )
            }

            if hardware.usbInventory.devices.isEmpty {
                CalmEmptyStateRow(icon: "cable.connector", message: "No USB devices detected.")
            } else {
                ForEach(Array(hardware.usbInventory.devices.enumerated()), id: \.element.id) { idx, dev in
                    if idx > 0 { Divider() }
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: DesignTokens.Spacing.xs) {
                            Text(dev.displayName)
                                .font(DesignTokens.Typography.body.weight(.semibold))
                            Spacer()
                            if dev.isRootHub {
                                StatusPill("Root Hub", tone: .neutral, showDot: false)
                            } else if dev.isHub {
                                StatusPill("Hub", tone: .accent, showDot: false)
                            }
                        }
                        HStack {
                            Text("\(dev.busPath) · \(dev.vendorId):\(dev.productId)")
                                .font(DesignTokens.Typography.monoData)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                            Spacer()
                            if let speed = dev.speedMbps {
                                Text("\(speed) Mbps")
                                    .font(DesignTokens.Typography.numericLabel)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                        }
                        HStack {
                            let details = [dev.manufacturer, dev.driver.map { "drv:\($0)" }]
                                .compactMap { $0 }
                                .joined(separator: " · ")
                            Text(details.isEmpty ? "Generic USB" : details)
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                            Spacer()
                            if let ma = dev.maxPowerMa {
                                Text("Max \(ma) mA")
                                    .font(DesignTokens.Typography.numericLabel)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                        }
                    }
                }
            }
        }
        .accessibilityIdentifier("power.hardware.usb")
    }

    private func pdoRow(_ pdo: UsbPdPdo) -> some View {
        HStack {
            Text("#\(pdo.index) · \(pdo.pdoType.displayLabel)")
                .font(DesignTokens.Typography.monoData)
                .foregroundStyle(DesignTokens.Colors.inkMuted)
            Spacer()
            Text("\(pdo.voltageLabel) · \(pdo.maxMa) mA · \(String(format: "%.1f W", pdo.maxWatts))")
                .font(DesignTokens.Typography.numericLabel)
        }
    }

    private func loadHardware(forceRefresh: Bool) async {
        await performAction(busy: { isLoading = $0 }, onError: { errorMessage = $0 }) {
            hardware = try await session.client.fetchPowerHardware(forceRefresh: forceRefresh)
        }
    }
}
