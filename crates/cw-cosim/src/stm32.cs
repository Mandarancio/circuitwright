// An STM32 for Renode, which Circuitwright starts with this file. Renode has
// the processor, its interrupts and the memory. What is at the pins is here,
// for it is to take the time that it takes on the chip: the clocks as the
// program sets them, the ports, timers, serial ports, I2C, SPI, the converter
// and the DMA. Made from ST's reference manuals RM0008, RM0091, RM0360,
// RM0090, RM0368, RM0383, RM0390, RM0444 and RM0454.
//
// It speaks with `remote.rs` over a socket. Each order says how long to run,
// what levels the pins have, and what has come over the buses. The answer
// comes at that time, or as soon as a pin or a bus has something new: until the
// next order the chip then stands still, in the middle of an instruction.

using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net.Sockets;
using System.Threading;
using System.Text;

using Antmicro.Renode.Core;
using Antmicro.Renode.Logging;
using Antmicro.Renode.Peripherals.Bus;
using Antmicro.Renode.Peripherals.CPU;
using Antmicro.Renode.Peripherals.IRQControllers;
using Antmicro.Renode.Peripherals.Memory;
using Antmicro.Renode.Peripherals.Miscellaneous;
using Antmicro.Renode.Time;

namespace Antmicro.Renode.Peripherals.Circuitwright
{
    public static class CircuitwrightExtensions
    {
        public static void Circuitwright(this Emulation emulation, int port, string word)
        {
            var client = new TcpClient();
            client.NoDelay = true;
            try
            {
                client.Connect("127.0.0.1", port);
            }
            catch(SocketException)
            {
                Environment.Exit(2);
            }
            // Whatever happens here or there, this ends with the one who started it.
            new Thread(() =>
            {
                var one = new byte[1];
                try
                {
                    while(client.Client.Receive(one, 1, SocketFlags.Peek) != 0)
                    {
                        Thread.Sleep(500);
                    }
                }
                catch(SocketException)
                {
                }
                Environment.Exit(0);
            }) { IsBackground = true }.Start();
            var stream = client.GetStream();
            var writer = new BinaryWriter(stream);
            writer.Write(Encoding.ASCII.GetBytes(word));
            try
            {
                new Chip(emulation, new BinaryReader(new BufferedStream(stream)), writer).Begin();
                // What comes after this is for when it cannot be compiled.
                Thread.Sleep(Timeout.Infinite);
            }
            catch(Exception error)
            {
                Console.Error.WriteLine(error);
                Environment.Exit(3);
            }
        }
    }

    // An address without anything: a pointer that went wrong, or a stack that is
    // too long.
    public class Nowhere : IDoubleWordPeripheral, IWordPeripheral, IBytePeripheral
    {
        public Nowhere(Chip chip, ulong from) => (this.chip, this.from) = (chip, from);

        public uint ReadDoubleWord(long offset) => Told("reads", offset);
        public ushort ReadWord(long offset) => (ushort)Told("reads", offset);
        public byte ReadByte(long offset) => (byte)Told("reads", offset);
        public void WriteDoubleWord(long offset, uint value) => Told("writes", offset);
        public void WriteWord(long offset, ushort value) => Told("writes", offset);
        public void WriteByte(long offset, byte value) => Told("writes", offset);

        public void Reset()
        {
        }

        private uint Told(string does, long offset)
        {
            chip.Stop($"a hard fault: it {does} 0x{from + (ulong)offset:x8}, where nothing is, at 0x{chip.Cpu.PC.RawValue:x8}");
            return 0;
        }

        private readonly Chip chip;
        private readonly ulong from;
    }

    // What is at a pin when its alternate function is chosen.
    public struct Signal
    {
        public char Kind;       // T, U, I or S
        public int Unit;
        public int Channel;     // of a timer, from 0
        public char Role;       // N, or the line of a bus
        public string Key => $"{Kind}{Unit}{Role}";
    }

    public class Alarm
    {
        public ulong At;
        public Action Does;
    }

    public class Chip
    {
        public Chip(Emulation emulation, BinaryReader orders, BinaryWriter answers)
        {
            this.emulation = emulation;
            this.orders = orders;
            this.answers = answers;
            var line = Encoding.ASCII.GetString(orders.ReadBytes(orders.ReadInt32()));
            var facts = line.Split('\n')[0].Split(' ');
            Family = facts[0];
            var ram = long.Parse(facts[1]);
            Crystal = ulong.Parse(facts[2]);
            Volts = double.Parse(facts[3], System.Globalization.CultureInfo.InvariantCulture);
            var size = long.Parse(facts[4]);
            Name = facts[5];
            foreach(var row in line.Split('\n').Skip(1).Where(row => row != ""))
            {
                ReadSignal(row.Split(' '));
            }
            var program = orders.ReadBytes(orders.ReadInt32());

            Machine = new Machine();
            emulation.AddMachine(Machine, "chip");
            IsSmall = Family == "f0" || Family == "g0" || Family == "l0";
            IsWide = Family == "l4" || Family == "g4";
            IsLarge = Family == "h7";
            HasFloats = Family == "f4" || IsWide || IsLarge;
            nvic = new NVIC(Machine, 8000000, (byte)(IsSmall ? 0xC0 : 0xF0));
            Bus = Machine.SystemBus;
            Cpu = new CortexM(Family == "f0" ? "cortex-m0" : Family == "g0" || Family == "l0" ? "cortex-m0+" : Family == "f1" ? "cortex-m3" : IsLarge ? "cortex-m7" : "cortex-m4f", Machine, nvic);
            Bus.Register(nvic, new BusPointRegistration(0xE000E000));
            Bus.Register((ICPU)Cpu, new CPURegistrationPoint());
            Machine.SetLocalName(Cpu, "cpu");
            nvic.IRQ.Connect(Cpu, 0);
            Cpu.InitVectorTableOffset = 0x08000000;

            Flash = new MappedMemory(Machine, size);
            var full = Enumerable.Repeat(Family == "l0" ? (byte)0 : (byte)0xff, (int)size).ToArray();
            program.CopyTo(full, 0);
            Flash.WriteBytes(0, full, 0, full.Length);
            Bus.Register(Flash, new BusPointRegistration(0x08000000));
            if(!IsLarge)
            {
                Bus.Register(Flash, new BusPointRegistration(0));
            }
            end = 0x20000000 + (ulong)ram;
            // The last piece of it is at a second place too, where the processor
            // has a way of its own to it: of some it is there alone.
            var (piece, isApart) = (Family, ram / 1024) switch
            {
                ("f4", _) => (64, true),
                ("l4", 40) => (8, false),
                ("l4", 64) => (16, false),
                ("l4", 96) => (32, true),
                ("l4", 320) => (64, false),
                ("g4", 32) => (10, false),
                ("g4", 112) => (16, false),
                ("l4" or "g4", _) => (32, false),
                _ => (0, true),
            };
            var main = ram - (isApart ? 0 : piece * 1024);
            Bus.Register(new MappedMemory(Machine, main), new BusPointRegistration(0x20000000));
            if(piece > 0)
            {
                var second = new MappedMemory(Machine, piece * 1024);
                Bus.Register(second, new BusPointRegistration(0x10000000));
                if(!isApart)
                {
                    Bus.Register(second, new BusPointRegistration(0x20000000 + (ulong)main));
                }
            }
            // Renode only takes note of it when a program goes where nothing is.
            void Nothing(ulong from, ulong to) => Bus.Register(new Nowhere(this, from), new BusRangeRegistration(from, to - from));
            if(IsLarge)
            {
                // The one memory that its DMA reaches, the processor's own for
                // code, and those next to the parts, which are at two places.
                void Some(long length, params ulong[] places)
                {
                    var memory = new MappedMemory(Machine, length * 1024);
                    foreach(var place in places)
                    {
                        Bus.Register(memory, new BusPointRegistration(place));
                    }
                }
                var isNew = Name.StartsWith("STM32H72") || Name.StartsWith("STM32H73");
                var (wide, near, last) = isNew ? (320, 32, 16) : Name == "STM32H742" ? (384, 48, 64) : (512, 288, 64);
                Some(64, 0);
                Some(wide, 0x24000000);
                Some(near, 0x30000000, 0x10000000);
                Some(last, 0x38000000);
                Some(4, 0x38800000);
                Nothing(0x10000, 0x08000000);
                Nothing(0x10000000 + (ulong)near * 1024, 0x18000000);
                Nothing(0x24000000 + (ulong)wide * 1024, 0x30000000);
                Nothing(0x30000000 + (ulong)near * 1024, 0x38000000);
                var about = new MappedMemory(Machine, 0x1000);
                Bus.Register(about, new BusPointRegistration(0x5C001000));
                // Of the later ones, which HAL asks for: V, and Z of an H723.
                about.WriteDoubleWord(0, isNew ? 0x10016483u : 0x20036450u);
            }
            else
            {
                Nothing((ulong)size, 0x08000000);
            }
            var above = 0x08000000 + (ulong)size;
            if(Family == "l0")
            {
                // What it keeps without a battery.
                Nothing(above, 0x08080000);
                above = 0x08080000 + 0x1800;
                Bus.Register(new MappedMemory(Machine, 0x1800), new BusPointRegistration(0x08080000));
            }
            Nothing(above, 0x10000000);
            Nothing(end, 0x22000000);
            Nothing(0x60000000, 0xE0000000);
            Nothing(0xF0000000, 0x100000000);
            SystemMemory();
            if(!IsSmall)
            {
                if(!IsLarge)
                {
                    Bus.Register(new BitBanding(Machine, 0x40000000), new BusRangeRegistration(0x42000000, 0x2000000));
                    Bus.Register(new BitBanding(Machine, 0x20000000), new BusRangeRegistration(0x22000000, 0x2000000));
                }
                dwt = new DWT(Machine, 8000000);
                Bus.Register(dwt, new BusPointRegistration(0xE0001000));
            }

            Clock = new Clocks(this);
            Dma = new Dmas(this);
            Exti = new Lines(this);
            Ports = new Port[8];
            var ports = IsLarge ? 0x58020000ul : Family == "f1" ? 0x40010800ul : Family == "f4" ? 0x40020000ul : Family == "f0" || IsWide ? 0x48000000ul : 0x50000000ul;
            for(var n = 0; n < 8; n++)
            {
                // An F1 has no port H: its converter is where that would be.
                Ports[n] = new Port(this, n, Family == "f1" && n == 7 ? 0x4001F000ul : ports + 0x400ul * (ulong)n);
            }
            Parts();
            emulation.MasterTimeSource.Quantum = TimeInterval.FromMicroseconds(Quantum);
            emulation.MasterTimeSource.AdvanceImmediately = true;
            Machine.ClockSource.AddClockEntry(new ClockEntry(1, TimeInterval.TicksPerSecond, Wake, Exti, "agenda", enabled: false, workMode: WorkMode.OneShot));
            var fault = Bus.ReadDoubleWord(0x0800000C) & ~1u;
            if(fault != 0xfffffffe)
            {
                Cpu.AddHook(fault, (_, __) => Faulted());
            }
            Clock.Changed();
            pins = Look();
        }

        // Begins when the first order says so.
        public void Begin()
        {
            TakeOrders();
            running = true;
            emulation.StartAll();
        }

        private void ReadSignal(string[] row)
        {
            var name = row[0];
            var end = 1;
            while(end < name.Length && char.IsDigit(name[end]))
            {
                end++;
            }
            var signal = new Signal { Kind = name[0], Unit = int.Parse(name.Substring(1, end - 1)) };
            if(signal.Kind == 'T')
            {
                signal.Channel = name[end + 1] - '1';
                signal.Role = name.EndsWith("N") ? 'N' : 'P';
            }
            else
            {
                signal.Role = name[end];
            }
            foreach(var place in row.Skip(1).Where(place => place != ""))
            {
                var (pin, function) = (place.Split(':')[0], int.Parse(place.Split(':')[1]));
                Signals.Add((16 * (pin[1] - 'A') + int.Parse(pin.Substring(2)), function, signal));
            }
        }

        // What ST writes into each chip: its number, its size, and how its
        // converter reads its own reference and temperature.
        private void SystemMemory()
        {
            var bytes = new Dictionary<ulong, uint[]>();
            uint[] id = { 0x00430029, 0x5836500D, 0x20313535 };
            var size = (uint)(Flash.Size / 1024);
            ulong from;
            long length = 0x1000;
            switch(Family)
            {
            case "f1":
                from = 0x1FFFF000;
                bytes[0x1FFFF7E0] = new[] { size | 0xffff0000 };
                bytes[0x1FFFF7E8] = id;
                bytes[0x1FFFF800] = new[] { 0x5AA500FFu };
                break;
            case "f0":
                from = 0x1FFFF000;
                // 30 and 110 degrees; the reference at 3.3 V.
                bytes[0x1FFFF7B8] = new[] { 1775u | 1527u << 16 };
                bytes[0x1FFFF7C0] = new[] { 0xffff | 1348u << 16 };
                bytes[0x1FFFF7AC] = id;
                bytes[0x1FFFF7CC] = new[] { size | 0xffff0000 };
                bytes[0x1FFFF800] = new[] { 0x55AA55AAu };
                break;
            case "h7":
                // 30 and 130 degrees at 3.3 V, of 16 bits.
                from = 0x1FF1E000;
                bytes[0x1FF1E800] = id;
                bytes[0x1FF1E820] = new[] { 12313u };
                bytes[0x1FF1E840] = new[] { 16284u };
                bytes[0x1FF1E860] = new[] { 24149u };
                bytes[0x1FF1E880] = new[] { size };
                break;
            case "l0":
                // 30 and 130 degrees, both at 3 V, as is that of those below.
                from = 0x1FF80000;
                bytes[0x1FF80050] = id.Take(2).ToArray();
                bytes[0x1FF80064] = id.Skip(2).ToArray();
                bytes[0x1FF80078] = new[] { 1671u | 695u << 16, size | 915u << 16 };
                break;
            case "g0":
            case "g4":
            case "l4":
                from = 0x1FFF7000;
                bytes[0x1FFF7590] = id;
                bytes[0x1FFF75E0] = new[] { size | 0xffff0000 };
                bytes[0x1FFF75A8] = new[] { 1038u | 1655u << 16 };
                bytes[0x1FFF75C8] = new[] { 0xffff | 1379u << 16 };
                break;
            default:
                from = 0x1FFF7000;
                bytes[0x1FFF7A10] = id;
                bytes[0x1FFF7A20] = new[] { size << 16 | 0xffff };
                bytes[0x1FFF7A28] = new[] { 0xffffu | 1502u << 16, 959u | 1207u << 16 };
                break;
            }
            var memory = new MappedMemory(Machine, length);
            Bus.Register(memory, new BusPointRegistration(from));
            foreach(var pair in bytes)
            {
                for(var n = 0; n < pair.Value.Length; n++)
                {
                    memory.WriteDoubleWord((long)(pair.Key - from) + 4 * n, pair.Value[n]);
                }
            }
        }

        // Of the H7, whose parts are at places of their own.
        private void LargeParts()
        {
            const int apb1 = 0xE8, apb2 = 0xF0;
            void Uart(int unit, ulong at, int enable, int bit, bool fast, int irq) => Uarts[unit - 1] = new Uart(this, unit, at, enable, bit, fast, irq, true);
            void Timer(int unit, ulong at, int enable, int bit, bool fast, int irq, int channels, int compares = -1, bool is32 = false) =>
                Timers[unit] = new Timer(this, unit, at, enable, bit, fast, irq, compares < 0 ? irq : compares, channels, is32);
            Uart(1, 0x40011000, apb2, 4, true, 37);
            Uart(2, 0x40004400, apb1, 17, false, 38);
            Uart(3, 0x40004800, apb1, 18, false, 39);
            Uart(4, 0x40004C00, apb1, 19, false, 52);
            Uart(5, 0x40005000, apb1, 20, false, 53);
            Uart(6, 0x40011400, apb2, 5, true, 71);
            Uart(7, 0x40007800, apb1, 30, false, 82);
            Uart(8, 0x40007C00, apb1, 31, false, 83);
            Uart(9, 0x58000C00, 0xF4, 3, false, 142);
            Spis[0] = new LargeSpi(this, 1, 0x40013000, apb2, 12, 35);
            Spis[1] = new LargeSpi(this, 2, 0x40003800, apb1, 14, 36);
            Spis[2] = new LargeSpi(this, 3, 0x40003C00, apb1, 15, 51);
            I2cs[0] = new NewI2c(this, 1, 0x40005400, apb1, 21, 31, 32);
            I2cs[1] = new NewI2c(this, 2, 0x40005800, apb1, 22, 33, 34);
            I2cs[2] = new NewI2c(this, 3, 0x40005C00, apb1, 23, 72, 73);
            Timer(1, 0x40010000, apb2, 0, true, 25, 4, 27);
            Timer(8, 0x40010400, apb2, 1, true, 44, 4, 46);
            Timer(2, 0x40000000, apb1, 0, false, 28, 4, -1, true);
            Timer(3, 0x40000400, apb1, 1, false, 29, 4);
            Timer(4, 0x40000800, apb1, 2, false, 30, 4);
            Timer(5, 0x40000C00, apb1, 3, false, 50, 4, -1, true);
            Timer(6, 0x40001000, apb1, 4, false, 54, 0);
            Timer(7, 0x40001400, apb1, 5, false, 55, 0);
            Timer(12, 0x40001800, apb1, 6, false, 43, 2);
            Timer(13, 0x40001C00, apb1, 7, false, 44, 1);
            Timer(14, 0x40002000, apb1, 8, false, 45, 1);
            Timer(15, 0x40014000, apb2, 16, true, 116, 2);
            Timer(16, 0x40014400, apb2, 17, true, 117, 1);
            Timer(17, 0x40014800, apb2, 18, true, 118, 1);
            var common = new AdcCommon(this, 0x40022300, 0xD8, 5);
            new WideAdc(this, 1, 0x40022000, 0xD8, 5, 18, common);
            new WideAdc(this, 2, 0x40022100, 0xD8, 5, 18, common);
            if(!Name.StartsWith("STM32H72") && !Name.StartsWith("STM32H73"))
            {
                // That of the others is of another kind.
                new WideAdc(this, 3, 0x58026000, 0xE0, 24, 127, new AdcCommon(this, 0x58026300, 0xE0, 24));
            }
            new FlashControl(this, 0x52002000);
            new Power(this, 0x58024800);
            new Watchdog(this, 0x58004800);
            new Checksum(this, 0x58024C00);
        }

        private void Parts()
        {
            if(IsLarge)
            {
                LargeParts();
                return;
            }
            var isNew = Family != "f1" && Family != "f4";
            var f4 = Family == "f4";
            var g0 = Family == "g0";
            var l0 = Family == "l0";
            void Uart(int unit, ulong at, int enable, int bit, bool fast, int irq) => Uarts[unit - 1] = new Uart(this, unit, at, enable, bit, fast, irq, isNew);
            void Spi(int unit, ulong at, int enable, int bit, bool fast, int irq) => Spis[unit - 1] = new Spi(this, unit, at, enable, bit, fast, irq);
            void I2c(int unit, ulong at, int bit, int irq, int errors) =>
                I2cs[unit - 1] = isNew ? new NewI2c(this, unit, at, l0 ? 0x38 : IsWide ? 0x58 : g0 ? 0x3C : 0x1C, bit, irq, errors) : new OldI2c(this, unit, at, f4 ? 0x40 : 0x1C, bit, irq, errors);
            void Timer(int unit, ulong at, int enable, int bit, bool fast, int irq, int channels, int compares = -1, bool is32 = false) =>
                Timers[unit] = new Timer(this, unit, at, enable, bit, fast, irq, compares < 0 ? irq : compares, channels, is32);
            // The enable registers.
            var (apb1, apb2) = f4 ? (0x40, 0x44) : l0 ? (0x38, 0x34) : IsWide ? (0x58, 0x60) : g0 ? (0x3C, 0x40) : (0x1C, 0x18);
            if(!l0)
            {
                Timer(1, f4 ? 0x40010000ul : 0x40012C00ul, apb2, f4 ? 0 : 11, true, IsSmall ? 13 : 25, 4, IsSmall ? 14 : 27);
            }
            Timer(3, 0x40000400, apb1, 1, false, IsSmall ? 16 : 29, 4);
            Timer(2, 0x40000000, apb1, 0, false, IsSmall ? 15 : 28, 4, -1, Family != "f1" && !l0);
            I2c(1, 0x40005400, 21, IsSmall ? 23 : 31, IsSmall ? 23 : 32);
            I2c(2, 0x40005800, 22, IsSmall ? 24 : 33, IsSmall ? 24 : 34);
            Spi(1, 0x40013000, apb2, 12, true, IsSmall ? 25 : 35);
            Spi(2, 0x40003800, apb1, 14, false, IsSmall ? 26 : 36);
            Uart(1, f4 ? 0x40011000ul : 0x40013800ul, apb2, f4 ? 4 : 14, true, IsSmall ? 27 : 37);
            Uart(2, 0x40004400, apb1, 17, false, IsSmall ? 28 : 38);
            if(!l0)
            {
                Uart(3, 0x40004800, apb1, 18, false, IsSmall ? 29 : 39);
            }
            if(l0)
            {
                Uart(4, 0x40004C00, apb1, 19, false, 14);
                Uart(5, 0x40005000, apb1, 20, false, 14);
                Uart(9, 0x40004800, apb1, 18, false, 29);
                I2c(3, 0x40007800, 30, 21, 21);
                Timer(6, 0x40001000, apb1, 4, false, 17, 0);
                Timer(7, 0x40001400, apb1, 5, false, 18, 0);
                Timer(21, 0x40010800, apb2, 2, true, 20, 2);
                Timer(22, 0x40011400, apb2, 5, true, 22, 2);
                new NewAdc(this, 0x40012400, apb2, 9);
            }
            else if(IsWide)
            {
                var g4 = Family == "g4";
                Spi(3, 0x40003C00, apb1, 15, false, 51);
                Uart(4, 0x40004C00, apb1, 19, false, 52);
                Uart(5, 0x40005000, apb1, 20, false, 53);
                Uart(9, 0x40008000, apb1 + 4, 0, false, g4 ? 91 : 70);
                I2c(3, g4 ? 0x40007800ul : 0x40005C00ul, g4 ? 30 : 23, g4 ? 92 : 72, g4 ? 93 : 73);
                Timer(4, 0x40000800, apb1, 2, false, 30, 4);
                Timer(5, 0x40000C00, apb1, 3, false, 50, 4, -1, true);
                Timer(6, 0x40001000, apb1, 4, false, 54, 0);
                Timer(7, 0x40001400, apb1, 5, false, 55, 0);
                Timer(8, 0x40013400, apb2, 13, true, 44, 4, 46);
                Timer(15, 0x40014000, apb2, 16, true, 24, 2);
                Timer(16, 0x40014400, apb2, 17, true, 25, 1);
                Timer(17, 0x40014800, apb2, 18, true, 26, 1);
                var at = g4 ? 0x50000000ul : 0x50040000ul;
                var common = new AdcCommon(this, at + 0x300, 0x4C, 13);
                new WideAdc(this, 1, at, 0x4C, 13, 18, common);
                new WideAdc(this, 2, at + 0x100, 0x4C, 13, 18, common);
            }
            else if(isNew)
            {
                Uart(4, 0x40004C00, apb1, 19, false, 29);
                Uart(5, 0x40005000, apb1, g0 ? 8 : 20, false, 29);
                if(g0)
                {
                    Uart(6, 0x40013C00, apb1, 9, false, 29);
                }
                else
                {
                    Uart(6, 0x40011400, apb2, 5, true, 29);
                    Uart(7, 0x40011800, apb2, 6, true, 29);
                    Uart(8, 0x40011C00, apb2, 7, true, 29);
                }
                Timer(6, 0x40001000, apb1, 4, false, 17, 0);
                Timer(7, 0x40001400, apb1, 5, false, 18, 0);
                Timer(14, 0x40002000, g0 ? apb2 : apb1, g0 ? 15 : 8, g0, 19, 1);
                Timer(15, 0x40014000, apb2, 16, true, 20, 2);
                Timer(16, 0x40014400, apb2, 17, true, 21, 1);
                Timer(17, 0x40014800, apb2, 18, true, 22, 1);
                new NewAdc(this, 0x40012400, apb2, g0 ? 20 : 9);
            }
            else
            {
                Spi(3, 0x40003C00, apb1, 15, false, 51);
                Uart(4, 0x40004C00, apb1, 19, false, 52);
                Uart(5, 0x40005000, apb1, 20, false, 53);
                Timer(4, 0x40000800, apb1, 2, false, 30, 4);
                Timer(5, 0x40000C00, apb1, 3, false, 50, 4, -1, f4);
                Timer(6, 0x40001000, apb1, 4, false, 54, 0);
                Timer(7, 0x40001400, apb1, 5, false, 55, 0);
                Timer(8, f4 ? 0x40010400ul : 0x40013400ul, apb2, f4 ? 1 : 13, true, 44, 4, 46);
                new OldAdc(this, f4 ? 0x40012000ul : 0x40012400ul, apb2, f4 ? 8 : 9);
            }
            if(f4)
            {
                I2c(3, 0x40005C00, 23, 72, 73);
                Uart(6, 0x40011400, apb2, 5, true, 71);
                Timer(9, 0x40014000, apb2, 16, true, 24, 2);
                Timer(10, 0x40014400, apb2, 17, true, 25, 1);
                Timer(11, 0x40014800, apb2, 18, true, 26, 1);
                Timer(12, 0x40001800, apb1, 6, false, 43, 2);
                Timer(13, 0x40001C00, apb1, 7, false, 44, 1);
                Timer(14, 0x40002000, apb1, 8, false, 45, 1);
            }
            new FlashControl(this, f4 ? 0x40023C00ul : 0x40022000ul);
            new Power(this, 0x40007000);
            new Watchdog(this, 0x40003000);
            new Checksum(this, f4 ? 0x40023000ul : 0x40023000ul);
        }

        // Interrupts: several parts can share one.
        public void Interrupt(object of, int number, bool is_)
        {
            if(!interrupts.TryGetValue(number, out var held))
            {
                interrupts[number] = held = new HashSet<object>();
            }
            var before = held.Count > 0;
            if(is_)
            {
                held.Add(of);
            }
            else
            {
                held.Remove(of);
            }
            if(before != held.Count > 0)
            {
                nvic.OnGPIO(number, held.Count > 0);
            }
        }

        // Time, in trillionths of a second.
        public ulong Now { get; private set; }

        // Renode counts in billionths.
        private ulong Elapsed => Machine.LocalTimeSource.ElapsedVirtualTime.Ticks * 1000 / TimeInterval.TicksPerNanosecond;

        // Brings the time up to the instruction that is being done, with all
        // that is due until then.
        public void Sync()
        {
            if(!running || waking)
            {
                return;
            }
            Cpu.SyncTime();
            Now = Math.Max(Now, Elapsed);
            Due();
        }

        public Alarm After(ulong time, Action does) => At(Now + time, does);

        public Alarm At(ulong time, Action does)
        {
            var alarm = new Alarm { At = Math.Max(time, Now), Does = does };
            var n = agenda.FindLastIndex(other => other.At <= alarm.At) + 1;
            agenda.Insert(n, alarm);
            if(n == 0)
            {
                Arm();
            }
            return alarm;
        }

        public void Cancel(ref Alarm alarm)
        {
            if(alarm != null)
            {
                agenda.Remove(alarm);
                alarm = null;
            }
        }

        private void Arm()
        {
            if(waking || agenda.Count == 0)
            {
                return;
            }
            var wait = Math.Max(1, agenda[0].At - Math.Min(agenda[0].At, Now));
            Machine.ClockSource.ExchangeClockEntryWith(Wake, entry => entry.With(period: (wait + 999) / 1000 * TimeInterval.TicksPerNanosecond, value: 0, enabled: true));
            if(running)
            {
                // Or the processor goes on for as long as it had planned.
                Cpu.RequestReturn();
            }
        }

        private void Wake()
        {
            if(waking)
            {
                return;
            }
            Now = Math.Max(Now, Math.Max(Elapsed, agenda.Count > 0 ? agenda[0].At : 0));
            Due();
        }

        private void Due()
        {
            if(waking)
            {
                return;
            }
            waking = true;
            var end = Now;
            while(agenda.Count > 0 && agenda[0].At <= end)
            {
                var alarm = agenda[0];
                agenda.RemoveAt(0);
                Now = alarm.At;
                alarm.Does();
                Settle();
            }
            Now = end;
            waking = false;
            Arm();
        }

        // Tells of what is new, if there is any, and waits for an order.
        public void Settle()
        {
            if(!running || settling)
            {
                return;
            }
            settling = true;
            while(true)
            {
                var (before, after) = (pins, Look());
                pins = after;
                if(before == after && words.Count == 0 && !isDue)
                {
                    break;
                }
                isDue = false;
                Answer();
                TakeOrders();
            }
            settling = false;
        }

        // Says something about a bus.
        public void Say(char what, int unit, ushort value = 0, uint more = 0) => words.Add((what, unit, value, more));

        private void TakeOrders()
        {
            while(true)
            {
                int what;
                try
                {
                    what = orders.ReadByte();
                }
                catch(IOException)
                {
                    Environment.Exit(0);
                    return;
                }
                var until = orders.ReadUInt64();
                var low = orders.ReadUInt64();
                var level = new UInt128(orders.ReadUInt64(), low);
                var news = new (char what, int unit, ushort value, uint more)[orders.ReadByte()];
                for(var n = 0; n < news.Length; n++)
                {
                    news[n] = ((char)orders.ReadByte(), orders.ReadByte(), orders.ReadUInt16(), orders.ReadUInt32());
                }
                switch((char)what)
                {
                case 'G':
                case 'P':
                case 'm':
                case 'M':
                case 'b':
                    Inside((char)what, until, news);
                    continue;
                case 's':
                    // It is held in its reset, where nothing happens.
                    offset += (long)until - Math.Min((long)until, (long)Now + offset);
                    SetLevel(level);
                    Answer();
                    continue;
                case 'z':
                    if(!running)
                    {
                        Answer();
                        continue;
                    }
                    byOrder = true;
                    resetAt = (long)Now + offset;
                    Cancel(ref deadline);
                    Machine.RequestReset();
                    return;
                }
                SetLevel(level);
                foreach(var word in news)
                {
                    Hear(word);
                }
                Cancel(ref deadline);
                var here = until <= (ulong)Math.Max(0, offset) ? 0 : until - (ulong)offset;
                if(here <= Now)
                {
                    isDue = true;
                    if(!running)
                    {
                        isDue = false;
                        Answer();
                        continue;
                    }
                    return;
                }
                deadline = At(here, () => { deadline = null; isDue = true; });
                return;
            }
        }

        // What a debugger asks, by the order's letter, its number and its words.
        private void Inside(char what, ulong number, (char what, int unit, ushort value, uint more)[] words)
        {
            var given = new MemoryStream();
            var to = new BinaryWriter(given);
            foreach(var word in words)
            {
                to.Write((byte)word.what);
                to.Write((byte)word.unit);
                to.Write(word.value);
                to.Write(word.more);
            }
            var bytes = given.ToArray();
            var at = (ulong)(uint)number;
            var length = (int)(number >> 32);
            // R0 to R14; PC, xPSR, MSP and PSP come apart, and then the floats.
            var floats = HasFloats ? 16 : 0;
            var answer = new MemoryStream();
            var told = new BinaryWriter(answer);
            switch(what)
            {
            case 'G':
                for(var n = 0; n < 15; n++)
                {
                    told.Write((uint)Cpu.GetRegister(n).RawValue);
                }
                told.Write((uint)(haltedAt ?? Cpu.PC.RawValue));
                told.Write(Cpu.XProgramStatusRegister);
                told.Write((uint)Cpu.GetRegister(MainStack).RawValue);
                told.Write((uint)Cpu.GetRegister(ProcessStack).RawValue);
                for(var n = 0; n < floats; n++)
                {
                    told.Write(Cpu.GetRegister(Floats + n).RawValue);
                }
                if(floats > 0)
                {
                    told.Write((uint)Cpu.GetRegister(FloatStatus).RawValue);
                }
                break;
            case 'P':
                for(var n = 0; n < 16; n++)
                {
                    var value = BitConverter.ToUInt32(bytes, 4 * n);
                    // Only what is new, for PC may not be set where it is.
                    if(n < 15 ? (uint)Cpu.GetRegister(n).RawValue != value : (uint)(haltedAt ?? Cpu.PC.RawValue) != value)
                    {
                        Cpu.SetRegister(n, RegisterValue.Create(value, 32));
                        haltedAt = n < 15 ? haltedAt : value;
                    }
                }
                for(var n = 0; n < floats; n++)
                {
                    Cpu.SetRegister(Floats + n, RegisterValue.Create(BitConverter.ToUInt64(bytes, 76 + 8 * n), 64));
                }
                break;
            case 'm':
                // Of the memory alone: to look at a part may change it.
                told.Write(Bus.ReadBytes(at, length, true));
                break;
            case 'M':
                Bus.WriteBytes(bytes.Take(length).ToArray(), at, true);
                break;
            case 'b':
                foreach(var old in breaks)
                {
                    Cpu.RemoveHook(old, OnBreak);
                }
                breaks = Enumerable.Range(0, (int)at).Select(n => (ulong)BitConverter.ToUInt32(bytes, 4 * n)).ToArray();
                foreach(var fresh in breaks)
                {
                    Cpu.AddHook(fresh, OnBreak);
                }
                Cpu.ActivateNewHooks();
                // A step is a block of one instruction, which is slow: not
                // for longer than a debugger wants something.
                var isDebugged = breaks.Length > 0 || length != 0;
                if(isDebugged != (usualBlock != null))
                {
                    var usual = usualBlock;
                    usualBlock = isDebugged ? Cpu.MaximumBlockSize : (int?)null;
                    Cpu.MaximumBlockSize = usual ?? 1;
                }
                steppedFrom = haltedAt ?? Cpu.PC.RawValue;
                if(isStepping != (length != 0))
                {
                    isStepping = length != 0;
                    Cpu.SetHookAtBlockBegin(isStepping ? OnBlock : (Action<ulong, uint>)null);
                }
                break;
            }
            answers.Write((uint)answer.Length);
            answers.Write(answer.ToArray());
            answers.Flush();
        }

        private void OnBreak(ICpuSupportingGdb cpu, ulong at) => Halt(at);

        private void OnBlock(ulong at, uint size)
        {
            // It begins where it is, unless that is over already.
            if(steppedFrom == at)
            {
                steppedFrom = null;
                return;
            }
            Halt(at);
        }

        // Waits for the debugger, before the instruction at an address.
        private void Halt(ulong at)
        {
            // A reset that is asked for comes a little later.
            if(!running || settling || byOrder)
            {
                return;
            }
            Sync();
            haltedAt = at;
            isHit = isDue = true;
            Settle();
            haltedAt = null;
        }

        private void Hear((char what, int unit, ushort value, uint more) word)
        {
            switch(word.what)
            {
            case 'u':
                Uarts[word.unit]?.Hear((byte)word.value);
                break;
            case 'x':
                Spis[word.unit]?.Hear(word.value);
                break;
            case 'y':
                Spis[word.unit]?.Begins(word.value);
                break;
            case 'd':
                I2cs[word.unit]?.Called((char)word.more, word.value);
                break;
            case 't':
                I2cs[word.unit]?.Hear(word.value, (byte)word.more);
                break;
            case 'a':
                // The second is for converters that take a difference.
                if(word.unit == 0)
                {
                    var of = asking.Count > 0 ? asking.Dequeue().of : null;
                    of?.Hear((int)word.more / 1e6);
                    AskNext();
                }
                break;
            }
        }

        // Asks for the voltage of a pin. One is asked for at a time, and one that
        // nobody waits for any more is asked for all the same.
        public void Measure(AdcBase of, int pin)
        {
            asking.Enqueue((of, pin));
            if(asking.Count == 1)
            {
                Say('A', 0, (ushort)pin);
            }
        }

        public void Forget(AdcBase of)
        {
            for(var n = asking.Count; n > 0; n--)
            {
                var (whose, pin) = asking.Dequeue();
                asking.Enqueue((whose == of ? null : whose, pin));
            }
        }

        private void AskNext()
        {
            while(asking.Count > 0 && asking.Peek().of == null)
            {
                asking.Dequeue();
            }
            if(asking.Count > 0)
            {
                Say('A', 0, (ushort)asking.Peek().pin);
            }
        }

        private void SetLevel(UInt128 level)
        {
            var changed = level ^ Level;
            Level = level;
            if(changed == 0)
            {
                return;
            }
            for(var pin = 0; pin < 128; pin++)
            {
                if((changed >> pin & 1) != 0)
                {
                    Exti.Edge(pin, (level >> pin & 1) != 0);
                    foreach(var signal in Ports[pin / 16].At(pin % 16).Where(signal => signal.Kind == 'T'))
                    {
                        Timers.GetValueOrDefault(signal.Unit)?.Edge(signal.Channel, (level >> pin & 1) != 0);
                    }
                }
            }
        }

        private (UInt128, UInt128, UInt128, UInt128) Look()
        {
            UInt128 driven = 0, high = 0, up = 0, down = 0;
            foreach(var port in Ports)
            {
                var (d, h, u, l) = port.Look();
                var shift = 16 * port.Number;
                driven |= (UInt128)d << shift;
                high |= (UInt128)h << shift;
                up |= (UInt128)u << shift;
                down |= (UInt128)l << shift;
            }
            return (driven, high, up, down);
        }

        // The pins of a bus, as the program has chosen them.
        private byte[] PinsOf(bool isDevice, params string[] keys)
        {
            return keys.Select(key => (byte)(Ports.Select(port => port.Find(key, isDevice)).FirstOrDefault(pin => pin >= 0, 255))).ToArray();
        }

        private void Answer()
        {
            var answer = new MemoryStream();
            var to = new BinaryWriter(answer);
            to.Write((ulong)((long)Now + offset));
            foreach(var of in new[] { pins.Item1, pins.Item2, pins.Item3, pins.Item4 })
            {
                to.Write((ulong)of);
                to.Write((ulong)(of >> 64));
            }
            void Of(int n, Bus bus, params string[] keys)
            {
                var state = bus?.State ?? default;
                to.Write(state.bit);
                to.Write(state.flags);
                to.Write(state.bits);
                to.Write(state.bit == 0 ? new byte[] { 255, 255, 255 } : PinsOf(bus.IsDevice, keys).Concat(new byte[] { 255 }).Take(3).ToArray());
                to.Write(state.bit == 0 ? (byte)0 : bus.Second ?? PinsOf(true, $"S{n + 1}N")[0]);
                to.Write(new byte[2]);
            }
            for(var n = 0; n < Uarts.Length; n++)
            {
                Of(n, Uarts[n], $"U{n + 1}T", $"U{n + 1}R");
            }
            for(var n = 0; n < 3; n++)
            {
                Of(n, Spis[n], $"S{n + 1}O", $"S{n + 1}I", $"S{n + 1}K");
            }
            for(var n = 0; n < 3; n++)
            {
                Of(n, I2cs[n], $"I{n + 1}D", $"I{n + 1}C");
            }
            var pc = running ? Cpu.PC.RawValue : 0;
            to.Write((uint)pc);
            var state = Condition((uint)pc, out var at);
            if(isHit)
            {
                state = 9;
                isHit = false;
            }
            to.Write(state);
            var told = trouble ?? "";
            if(state == 7 && told == "")
            {
                told = at;
            }
            var some = words.Take(255).ToArray();
            words.Clear();
            var text = Encoding.UTF8.GetBytes(told).Take(255).ToArray();
            to.Write((byte)some.Length);
            to.Write((byte)text.Length);
            foreach(var word in some)
            {
                to.Write((byte)word.what);
                to.Write((byte)word.unit);
                to.Write(word.value);
                to.Write(word.more);
            }
            to.Write(text);
            try
            {
                answers.Write(answer.ToArray());
            }
            catch(IOException)
            {
                Environment.Exit(0);
            }
        }

        // 7 when it has crashed, 3 when it sleeps.
        private byte Condition(uint pc, out string why)
        {
            why = "";
            if(!running)
            {
                return 1;
            }
            if(trouble != null)
            {
                return 7;
            }
            var exception = Cpu.XProgramStatusRegister & 0x1ff;
            uint Half(uint at) => at >= 0x08000000 && at < 0x08000000 + Flash.Size || at >= 0x20000000 && at < end || IsLarge && (at < 0x10000 || at >= 0x24000000 && at < 0x24050000) ? Bus.ReadWord(at) : 0u;
            if(exception == 3)
            {
                why = $"a hard fault, at 0x{faultedAt:x8}";
                return 7;
            }
            // What the startup code has for all interrupts without a handler.
            if(exception > 15 && Half(pc) == 0xE7FE)
            {
                why = $"interrupt {exception - 16} came, and the program has no handler for it, at 0x{pc:x8}";
                return 7;
            }
            var before = Half(pc - 2);
            return (byte)(before == 0xBF30 || before == 0xBF20 ? 3 : 1);
        }

        private void Faulted()
        {
            var stack = (Cpu.LR.RawValue & 4) != 0 ? Cpu.PSPCURR.RawValue : Cpu.SP.RawValue;
            faultedAt = Bus.ReadDoubleWord(stack + 24);
        }

        // What cannot be simulated, in words for the user.
        public void Stop(string why) => trouble ??= why;

        // Once for a reset, whoever asked for it: Renode resets all its parts.
        public void WasReset()
        {
            if(!running)
            {
                return;
            }
            agenda.Clear();
            words.Clear();
            asking.Clear();
            deadline = null;
            waking = settling = false;
            interrupts.Clear();
            Now = Math.Max(Now, Elapsed);
            Clock.WasSoftware = !byOrder;
            if(byOrder)
            {
                // As long as Renode took for it is not time of the board.
                trouble = null;
                offset = resetAt - (long)Now;
            }
            else
            {
                Say('Z', 0);
            }
            byOrder = false;
            At(Now, () => isDue = true);
        }

        public readonly string Family;
        // Its interrupts are those of a small core, or its parts are where they
        // are on the L4 and G4.
        public readonly bool IsSmall, IsWide, HasFloats;
        // An H7.
        public readonly bool IsLarge;
        public readonly string Name;
        public readonly ulong Crystal;
        public readonly double Volts;
        public readonly IMachine Machine;
        public readonly IBusController Bus;
        public readonly CortexM Cpu;
        public readonly MappedMemory Flash;
        public readonly Clocks Clock;
        public readonly Dmas Dma;
        public readonly Lines Exti;
        public readonly Port[] Ports;
        public readonly Uart[] Uarts = new Uart[9];
        public readonly SpiBase[] Spis = new SpiBase[3];
        public readonly I2cBase[] I2cs = new I2cBase[3];
        public readonly Dictionary<int, Timer> Timers = new Dictionary<int, Timer>();
        public readonly List<(int pin, int function, Signal signal)> Signals = new List<(int, int, Signal)>();
        public UInt128 Level;

        public void Speed(ulong hertz)
        {
            // Of ten clocks about eight are an instruction's first: the rest
            // are waits for the flash, and jumps.
            Cpu.PerformanceInMips = (uint)Math.Max(1, (hertz * 8 / 10 + 500000) / 1000000);
            nvic.Frequency = hertz;
            if(dwt != null)
            {
                dwt.Frequency = (uint)hertz;
            }
        }

        private readonly Emulation emulation;
        private readonly BinaryReader orders;
        private readonly BinaryWriter answers;
        private readonly NVIC nvic;
        private readonly DWT dwt;
        private readonly Dictionary<int, HashSet<object>> interrupts = new Dictionary<int, HashSet<object>>();
        private readonly List<Alarm> agenda = new List<Alarm>();
        private readonly List<(char what, int unit, ushort value, uint more)> words = new List<(char, int, ushort, uint)>();
        private readonly Queue<(AdcBase of, int pin)> asking = new Queue<(AdcBase, int)>();
        private readonly ulong end;
        public long Memory => (long)(end - 0x20000000);
        private (UInt128, UInt128, UInt128, UInt128) pins;
        private Alarm deadline;
        private bool isDue;
        // For a debugger: its breakpoints, where it has stopped, whether that is
        // still to be told, and the instruction that is the one step.
        private ulong[] breaks = new ulong[0];
        private bool isStepping, isHit;
        private int? usualBlock;
        private ulong? haltedAt, steppedFrom;
        // Renode's numbers of these registers.
        private const int MainStack = 107, ProcessStack = 108, Floats = 42, FloatStatus = 74;
        private bool running;
        private bool waking;
        private bool settling;
        private bool byOrder;
        private long resetAt;
        private long offset;
        private uint faultedAt;
        private string trouble;

        private const ulong Quantum = 100;
    }

    // A part with registers, which are words in `R` unless it does something else
    // with them.
    public abstract class Part : IDoubleWordPeripheral, IWordPeripheral, IBytePeripheral, IKnownSize
    {
        protected Part(Chip chip, ulong at, int enable = -1, int bit = 0, int size = 0x400)
        {
            Chip = chip;
            this.enable = enable;
            this.bit = bit;
            Size = size;
            R = new uint[size / 4];
            chip.Bus.Register(this, new BusPointRegistration(at));
            if(enable >= 0)
            {
                chip.Clock.Users.Add((enable, bit, this));
            }
        }

        public long Size { get; }

        // Without its clock a part does nothing and reads as 0, a mistake that
        // programs have.
        public bool IsOn => enable < 0 || Chip.Clock.IsOn(enable, bit);

        public uint ReadDoubleWord(long offset) => Access(offset, 4);

        public ushort ReadWord(long offset) => (ushort)(Access(offset, 2) >> (int)(offset & 2) * 8);

        public byte ReadByte(long offset) => (byte)(Access(offset, 1) >> (int)(offset & 3) * 8);

        public void WriteDoubleWord(long offset, uint value) => Put(offset, value, 4);

        public void WriteWord(long offset, ushort value) => Put(offset, value, 2);

        public void WriteByte(long offset, byte value) => Put(offset, value, 1);

        private uint Access(long offset, int width)
        {
            Chip.Sync();
            if(!IsOn)
            {
                return 0;
            }
            var value = Read((int)offset & ~3, width);
            Chip.Settle();
            return value;
        }

        private void Put(long offset, uint value, int width)
        {
            Chip.Sync();
            if(!IsOn)
            {
                return;
            }
            var at = (int)offset & ~3;
            if(width < 4 && !IsNarrow(at))
            {
                // The rest of the register stays.
                var shift = (int)(offset & 3) * 8;
                var mask = (width == 2 ? 0xffffu : 0xffu) << shift;
                value = Kept(at) & ~mask | value << shift & mask;
            }
            Write(at, value, width);
            Chip.Settle();
        }

        // Whether a register takes what is written as it is, whatever its width.
        protected virtual bool IsNarrow(int at) => false;

        protected virtual uint Kept(int at) => R[at / 4];

        protected virtual uint Read(int at, int width) => R[at / 4];

        protected virtual void Write(int at, uint value, int width) => R[at / 4] = value;

        public virtual void Reset() => Array.Clear(R, 0, R.Length);

        // The clock that it goes by has changed.
        public virtual void Reclock()
        {
        }

        public readonly uint[] R;
        protected readonly Chip Chip;

        private readonly int enable;
        private readonly int bit;
    }

    // The clocks (RCC).
    public class Clocks : Part
    {
        public Clocks(Chip chip) : base(chip, chip.Family == "f4" ? 0x40023800ul : chip.IsLarge ? 0x58024400ul : 0x40021000ul, size: chip.IsLarge ? 0x200 : 0x400)
        {
            family = chip.Family;
            Reset();
        }

        public readonly List<(int enable, int bit, Part part)> Users = new List<(int, int, Part)>();

        public bool WasSoftware;

        public bool IsOn(int register, int bit) => (R[register / 4] >> bit & 1) != 0;

        public override void Reset()
        {
            base.Reset();
            R[0] = family switch { "g0" or "g4" => 0x500, "l4" => 0x63, "l0" => 0x300, "h7" => 0xC025, _ => 0x83 };
            var status = StatusAt;
            R[status / 4] = (family == "g0" ? 1u << 26 : 0) | (WasSoftware ? 1u << 28 : family == "g0" ? 1u << 27 : 3u << 26);
            if(family == "f4")
            {
                R[1] = 0x24003010;
            }
            if(family == "g0")
            {
                R[3] = 0x1000;
            }
            if(Chip.IsWide)
            {
                R[2] = family == "g4" ? 5u : 0;
                R[3] = 0x1000;
                R[0x48 / 4] = 0x100;
                R[status / 4] |= family == "l4" ? 0x600u : 0;
            }
            if(family == "l0")
            {
                R[1] = 0xB000;
                R[0x30 / 4] = 0x100;
            }
            if(family == "f0" || family == "f1")
            {
                R[0x14 / 4] = 0x14;
            }
            if(Chip.IsLarge)
            {
                R[0x24 / 4] = 0;
                R[status / 4] = 0;
                // Why it began is at a place of its own.
                R[0xD0 / 4] = WasSoftware ? 0x015A0000u : 0x00FA0000u;
                R[0x28 / 4] = 0x02020200;
                R[0x2C / 4] = 0x01FF0000;
                R[0x30 / 4] = R[0x38 / 4] = R[0x40 / 4] = 0x01010280;
            }
            if(Chip.Clock == this)
            {
                Chip.WasReset();
                Changed();
            }
        }

        // Where it says why it began, and where its slow clocks are.
        private int StatusAt => family switch { "f4" => 0x74, "g0" => 0x60, "l0" => 0x50, "l4" or "g4" => 0x94, "h7" => 0x74, _ => 0x24 };
        private int SlowAt => family switch { "f4" => 0x70, "g0" => 0x5C, "l0" => -1, "l4" or "g4" => 0x90, "h7" => 0x70, _ => 0x20 };

        protected override void Write(int at, uint value, int width)
        {
            var before = R[at / 4];
            R[at / 4] = value;
            var g0 = family == "g0" || Chip.IsWide;
            // An oscillator is ready at once.
            void Ready(int on, int ready)
            {
                R[at / 4] = R[at / 4] & ~(1u << ready) | (value >> on & 1) << ready;
            }
            if(at == 0)
            {
                if(family == "h7")
                {
                    R[0] |= 0xC020;
                    Ready(7, 8);
                    Ready(12, 13);
                }
                if(family == "l0" || family == "h7")
                {
                    Ready(0, 2);
                }
                if(family == "l0")
                {
                    Ready(3, 4);
                    Ready(8, 9);
                }
                else if(family != "h7")
                {
                    Ready(g0 ? 8 : 0, g0 ? 10 : 1);
                }
                if(family == "l4")
                {
                    Ready(0, 1);
                }
                Ready(16, 17);
                Ready(24, 25);
                if((value >> 16 & 1) != 0 && Chip.Crystal == 0)
                {
                    Chip.Stop("the program starts its external clock, and nothing says how fast that is: put a crystal with its frequency on the pins OSC_IN and OSC_OUT, or say so, as `clock 8MHz` after the file");
                }
                if(family == "f4" || family == "l4" || family == "h7")
                {
                    Ready(26, 27);
                    Ready(28, 29);
                }
            }
            else if(at == 0xD0 && family == "h7")
            {
                R[at / 4] = (value >> 16 & 1) != 0 ? 0 : before;
            }
            else if(at == SlowAt || at == StatusAt)
            {
                Ready(0, 1);
                if(family == "l0")
                {
                    Ready(8, 9);
                }
                if((value >> (g0 || family == "l0" ? 23 : 24) & 1) != 0 && at == StatusAt && family != "h7")
                {
                    R[at / 4] &= 0x00ffffff;
                }
            }
            else if(family == "f0" && at == 0x34)
            {
                Ready(0, 1);
                Ready(16, 17);
            }
            else if(at == (family == "l0" ? 8 : Chip.IsWide ? 0x98 : -1))
            {
                Ready(0, 1);
            }
            else
            {
                // A part is held in its reset by the register that goes with that
                // which switches it on.
                var (away, first, last) = family == "f4" ? (0x20, 0x10, 0x24) : family == "l0" ? (0x10, 0x1C, 0x28) : family == "h7" ? (0x58, 0x7C, 0x9C) : Chip.IsWide ? (0x20, 0x28, 0x40) : g0 ? (0x10, 0x24, 0x30) : (at == 0x28 ? -0x14 : 0xC, 0xC, 0x28);
                if(at >= first && at <= last && !(family == "f1" && at == 0x28))
                {
                    var gone = value & ~before;
                    foreach(var user in Users.Where(user => user.enable == at + away && (gone >> user.bit & 1) != 0).ToArray())
                    {
                        user.part.Reset();
                    }
                }
            }
            Changed();
        }

        // Works out all clocks anew.
        public void Changed()
        {
            uint Field(int at, int shift, int bits) => R[at / 4] >> shift & (1u << bits) - 1;
            ulong Divided(ulong by, uint code) => code < 8 ? by : by >> (int)(code - 7 + (code > 11 ? 1 : 0));
            ulong Slower(ulong by, uint code) => code < 4 ? by : by >> (int)(code - 3);
            var (crystal, old) = (Chip.Crystal, (Core, Bus1, Bus2));
            ulong system;
            uint bus1, bus2;
            switch(family)
            {
            case "f1":
                {
                    Inner = 8000000;
                    var input = Field(4, 16, 1) == 0 ? Inner / 2 : Field(4, 17, 1) == 0 ? crystal : crystal / 2;
                    var chosen = Field(4, 0, 2);
                    system = chosen == 1 ? crystal : chosen == 2 ? input * Math.Min(Field(4, 18, 4) + 2, 16) : Inner;
                    R[1] = R[1] & ~0xCu | chosen << 2;
                    Core = Divided(system, Field(4, 4, 4));
                    (bus1, bus2) = (Field(4, 8, 3), Field(4, 11, 3));
                    break;
                }
            case "f0":
                {
                    Inner = 8000000;
                    var from = Field(4, 15, 2);
                    var ahead = Field(0x2C, 0, 4) + 1;
                    var input = from == 0 ? Inner / 2 : (from == 1 ? Inner : from == 2 ? crystal : 48000000) / ahead;
                    var chosen = Field(4, 0, 2);
                    system = chosen == 1 ? crystal : chosen == 2 ? input * Math.Min(Field(4, 18, 4) + 2, 16) : chosen == 3 ? 48000000 : Inner;
                    R[1] = R[1] & ~0xCu | chosen << 2;
                    Core = Divided(system, Field(4, 4, 4));
                    bus1 = bus2 = Field(4, 8, 3);
                    break;
                }
            case "h7":
                {
                    Inner = 64000000ul >> (int)Field(0, 3, 2);
                    var chosen = Field(0x10, 0, 3);
                    system = chosen == 0 ? Inner : chosen == 1 ? 4000000 : chosen == 2 ? crystal : Turned(1, 'P');
                    R[4] = R[4] & ~0x38u | chosen << 3;
                    Core = Divided(system, Field(0x18, 8, 4));
                    (bus1, bus2) = (Field(0x1C, 4, 3), Field(0x1C, 8, 3));
                    break;
                }
            case "l0":
                {
                    Inner = 16000000;
                    var turns = new ulong[] { 3, 4, 6, 8, 12, 16, 24, 32, 48 }[Math.Min(Field(0xC, 18, 4), 8)];
                    var half = Field(0, 3, 1) == 0 ? Inner : Inner / 4;
                    var chosen = Field(0xC, 0, 2);
                    system = chosen == 0 ? 65536ul << (int)Math.Min(Field(4, 13, 3), 6) : chosen == 1 ? half : chosen == 2 ? crystal
                        : (Field(0xC, 16, 1) == 0 ? half : crystal) * turns / (Field(0xC, 22, 2) + 1);
                    R[3] = R[3] & ~0xCu | chosen << 2;
                    Core = Divided(system, Field(0xC, 4, 4));
                    (bus1, bus2) = (Field(0xC, 8, 3), Field(0xC, 11, 3));
                    break;
                }
            case "l4":
            case "g4":
                {
                    Inner = 16000000;
                    var speeds = new ulong[] { 100, 200, 400, 800, 1000, 2000, 4000, 8000, 16000, 24000, 32000, 48000 };
                    var slow = family == "g4" ? 0 : 1000 * speeds[Math.Min(Field(0, 3, 1) != 0 ? Field(0, 4, 4) : Field(0x94, 8, 4), 11)];
                    var from = Field(0xC, 0, 2);
                    var turned = (from == 3 ? crystal : from == 2 ? Inner : slow) / (Field(0xC, 4, family == "g4" ? 4 : 3) + 1) * Field(0xC, 8, 7);
                    var by = Field(0xC, 27, 5);
                    Measures = turned / (by != 0 ? by : Field(0xC, 17, 1) != 0 ? 17ul : 7);
                    var chosen = Field(8, 0, 2);
                    system = chosen == 0 ? slow : chosen == 1 ? Inner : chosen == 2 ? crystal : turned / (2 * (Field(0xC, 25, 2) + 1));
                    R[2] = R[2] & ~0xCu | chosen << 2;
                    Core = Divided(system, Field(8, 4, 4));
                    (bus1, bus2) = (Field(8, 8, 3), Field(8, 11, 3));
                    break;
                }
            case "g0":
                {
                    Inner = 16000000;
                    var input = Field(0xC, 0, 2) == 3 ? crystal : Inner;
                    var chosen = Field(8, 0, 3);
                    system = chosen == 1 ? crystal : chosen == 2 ? input / (Field(0xC, 4, 3) + 1) * Field(0xC, 8, 7) / (Field(0xC, 29, 3) + 1)
                        : chosen >= 3 ? 32768 : Inner >> (int)Field(0, 11, 3);
                    R[2] = R[2] & ~0x38u | chosen << 3;
                    Core = Divided(system, Field(8, 8, 4));
                    bus1 = bus2 = Field(8, 12, 3);
                    break;
                }
            default:
                {
                    Inner = 16000000;
                    var input = (Field(4, 22, 1) == 0 ? Inner : crystal) / Math.Max(1, Field(4, 0, 6)) * Field(4, 6, 9);
                    var chosen = Field(8, 0, 2);
                    system = chosen == 1 ? crystal : chosen == 2 ? input / (2 * (Field(4, 16, 2) + 1)) : chosen == 3 ? input / Math.Max(2, Field(4, 28, 3)) : Inner;
                    R[2] = R[2] & ~0xCu | chosen << 2;
                    Core = Divided(system, Field(8, 4, 4));
                    (bus1, bus2) = (Field(8, 10, 3), Field(8, 13, 3));
                    break;
                }
            }
            System = system;
            // A program that sets its PLL before its crystal is there.
            Core = Math.Max(Core, 1000);
            // The buses of an H7 may be slower than its processor.
            Wide = family == "h7" ? Math.Max(1000, Divided(Core, Field(0x18, 0, 4))) : Core;
            (Bus1, Bus2) = (Slower(Wide, bus1), Slower(Wide, bus2));
            (Timers1, Timers2) = (bus1 < 4 ? Bus1 : 2 * Bus1, bus2 < 4 ? Bus2 : 2 * Bus2);
            if((Core, Bus1, Bus2) != old || family == "h7")
            {
                Chip.Speed(Core);
                foreach(var user in Users)
                {
                    user.part.Reclock();
                }
            }
        }

        // What a part with a clock of its choice has chosen, at a place of CCIPR.
        public uint Choice(int shift) => R[(family == "l0" ? 0x4C : Chip.IsWide ? 0x88 : 0x54) / 4] >> shift & 3;

        // What comes out of a PLL of an H7.
        private ulong Turned(int which, char end)
        {
            uint Field(int at, int shift, int bits) => R[at / 4] >> shift & (1u << bits) - 1;
            var from = Field(0x28, 0, 2) switch { 0 => Inner, 1 => 4000000ul, 2 => Chip.Crystal, _ => 0ul };
            var ahead = Field(0x28, 8 * which - 4, 6);
            var at = 0x30 + 8 * (which - 1);
            if(ahead == 0 || (R[0] >> 22 + 2 * which & 1) == 0)
            {
                return 0;
            }
            var part = Field(0x2C, 4 * (which - 1), 1) != 0 ? Field(at + 4, 3, 13) : 0;
            var turned = from * ((Field(at, 0, 9) + 1ul) * 8192 + part) / 8192 / ahead;
            return turned / (Field(at, end == 'P' ? 9 : end == 'Q' ? 16 : 24, 7) + 1);
        }

        // The clock that a part of an H7 has chosen for its bus.
        public ulong Chosen(char kind, int unit)
        {
            uint Code(int at, int shift, int bits) => R[at / 4] >> shift & (1u << bits) - 1;
            var any = Code(0x4C, 28, 2) switch { 0 => Inner, 1 => 4000000ul, _ => Chip.Crystal };
            switch(kind)
            {
            case 'U':
                var own = unit == 1 || unit == 6 ? Bus2 : unit == 9 ? Slower3 : Bus1;
                return (unit == 9 ? Code(0x58, 0, 3) : Code(0x54, unit == 1 || unit == 6 ? 3 : 0, 3))
                    switch { 0 => own, 1 => Turned(2, 'Q'), 2 => Turned(3, 'Q'), 3 => Inner, 4 => 4000000, _ => 32768 };
            case 'I':
                return Code(0x54, 12, 2) switch { 0 => Bus1, 1 => Turned(3, 'R'), 2 => Inner, _ => 4000000 };
            case 'S':
                return Code(0x50, 12, 3) switch { 0 => Turned(1, 'Q'), 1 => Turned(2, 'P'), 2 => Turned(3, 'P'), 4 => any, _ => 0 };
            default:
                return Code(0x58, 16, 2) switch { 0 => Turned(2, 'P'), 1 => Turned(3, 'R'), _ => any };
            }
        }

        // Of the domain that LPUART1 is in.
        private ulong Slower3 => (R[0x20 / 4] >> 4 & 7) < 4 ? Wide : Wide >> (int)(R[0x20 / 4] >> 4 & 7) - 3;

        // That of the wide buses, of which the others are made.
        public ulong Wide { get; private set; }
        public ulong Inner { get; private set; }
        // The PLL's way out for the converters.
        public ulong Measures { get; private set; }
        public ulong System { get; private set; }
        public ulong Core { get; private set; }
        public ulong Bus1 { get; private set; }
        public ulong Bus2 { get; private set; }
        public ulong Timers1 { get; private set; }
        public ulong Timers2 { get; private set; }

        private readonly string family;
    }

    // A port of sixteen pins (GPIO).
    public class Port : Part
    {
        public Port(Chip chip, int number, ulong at) : base(chip, at, chip.Family == "f1" ? 0x18 : chip.Family == "f4" ? 0x30 : chip.Family == "f0" ? 0x14 : chip.Family == "l0" ? 0x2C : chip.IsWide ? 0x4C : chip.IsLarge ? 0xE0 : 0x34,
            chip.Family == "f1" ? number + 2 : chip.Family == "f0" ? number + 17 : number)
        {
            Number = number;
            isOld = chip.Family == "f1";
            signals = chip.Signals.Where(row => row.pin / 16 == number).ToLookup(row => row.pin % 16, row => (row.function, row.signal));
            Reset();
        }

        public readonly int Number;

        public override void Reset()
        {
            base.Reset();
            if(isOld)
            {
                R[0] = R[1] = 0x44444444;
            }
            else
            {
                // The pins of the debugger, which are its own at first.
                var analog = Chip.Family == "g0" || Chip.Family == "l0";
                if(Chip.IsWide || Chip.IsLarge)
                {
                    R[0] = Number == 0 ? 0xABFFFFFF : Number == 1 ? 0xFFFFFEBF : 0xFFFFFFFF;
                    R[3] = Number == 0 ? 0x64000000u : Number == 1 ? 0x100u : 0;
                    return;
                }
                R[0] = Number == 0 ? analog ? 0xEBFFFFFF : Chip.Family == "f4" ? 0xA8000000 : 0x28000000 : analog ? 0xFFFFFFFF : Chip.Family == "f4" && Number == 1 ? 0x280u : 0;
                R[3] = Number == 0 ? Chip.Family == "f4" ? 0x64000000u : 0x24000000u : Chip.Family == "f4" && Number == 1 ? 0x100u : 0;
            }
        }

        private int Output => isOld ? 3 : 5;

        protected override uint Kept(int at) => at == (isOld ? 0x10 : 0x18) || at == (isOld ? 0x14 : 0x28) ? 0 : base.Kept(at);

        protected override uint Read(int at, int width)
        {
            if(at != (isOld ? 8 : 0x10))
            {
                return base.Read(at, width);
            }
            var level = (uint)(Chip.Level >> 16 * Number) & 0xffff;
            return isOld ? level : level & ~Mask(3);
        }

        protected override void Write(int at, uint value, int width)
        {
            if(at == (isOld ? 0x10 : 0x18))
            {
                R[Output] = R[Output] & ~(value >> 16) | value & 0xffff;
            }
            else if(at == (isOld ? 0x14 : 0x28))
            {
                R[Output] &= ~value;
            }
            else if(at == 4 * Output)
            {
                R[Output] = value & 0xffff;
            }
            else if(at != (isOld ? 8 : 0x10) && at != (isOld ? 0x18 : 0x1C))
            {
                base.Write(at, value, width);
            }
        }

        // The pins in a mode of MODER.
        private uint Mask(uint mode)
        {
            var mask = 0u;
            for(var pin = 0; pin < 16; pin++)
            {
                mask |= (R[0] >> 2 * pin & 3) == mode ? 1u << pin : 0;
            }
            return mask;
        }

        // The signals that are at a pin now.
        public IEnumerable<Signal> At(int pin)
        {
            if(isOld)
            {
                var map = Chip.Exti.Map;
                return signals[pin].Where(row => row.function == Moved(map, row.signal)).Select(row => row.signal);
            }
            if((R[0] >> 2 * pin & 3) != 2)
            {
                return Enumerable.Empty<Signal>();
            }
            var function = R[8 + pin / 8] >> 4 * (pin % 8) & 15;
            return signals[pin].Where(row => row.function == function).Select(row => row.signal);
        }

        // Where a part of an F1 is, by AFIO_MAPR.
        private static int Moved(uint map, Signal signal)
        {
            var (shift, bits) = (signal.Kind, signal.Unit) switch
            {
                ('S', 1) => (0, 1),
                ('I', 1) => (1, 1),
                ('U', 1) => (2, 1),
                ('U', 2) => (3, 1),
                ('U', 3) => (4, 2),
                ('T', 1) => (6, 2),
                ('T', 2) => (8, 2),
                ('T', 3) => (10, 2),
                ('T', 4) => (12, 1),
                ('S', 3) => (28, 1),
                _ => (0, 0),
            };
            return (int)(map >> shift & (1u << bits) - 1);
        }

        private int Config(int pin) => (int)(R[pin / 8] >> 4 * (pin % 8) & 15);

        // Where a line of a bus is, or -1. A device hears what the controller says.
        public int Find(string key, bool isDevice)
        {
            if(!keys.TryGetValue(key, out var pins))
            {
                keys[key] = pins = signals.Where(row => row.Any(one => one.signal.Kind != 'T' && one.signal.Key == key)).Select(row => row.Key).ToArray();
            }
            foreach(var pin in pins)
            {
                // What an F1 hears is at its pin whatever that is set to.
                var hears = key.EndsWith("R") || key.StartsWith("S") && (key.EndsWith("N") || key.EndsWith("I") != isDevice);
                if((!isOld || hears || Config(pin) % 4 != 0 && Config(pin) >= 8) && IsOn && At(pin).Any(signal => signal.Key == key))
                {
                    return 16 * Number + pin;
                }
            }
            return -1;
        }

        public (uint, uint, uint, uint) Look()
        {
            uint driven = 0, high = 0, up = 0, down = 0;
            var output = R[Output];
            for(var pin = 0; pin < 16; pin++)
            {
                var bit = 1u << pin;
                bool isOutput, isOpen, isOther;
                if(isOld)
                {
                    var config = Config(pin);
                    isOutput = config % 4 != 0;
                    isOpen = (config & 4) != 0;
                    isOther = (config & 8) != 0;
                    if(config == 8)
                    {
                        up |= output & bit;
                        down |= ~output & bit;
                    }
                }
                else
                {
                    var mode = R[0] >> 2 * pin & 3;
                    (isOutput, isOther, isOpen) = (mode == 1 || mode == 2, mode == 2, (R[1] & bit) != 0);
                    var pull = R[3] >> 2 * pin & 3;
                    up |= pull == 1 ? bit : 0;
                    down |= pull == 2 ? bit : 0;
                }
                if(!isOutput)
                {
                    continue;
                }
                var level = (output & bit) != 0;
                if(isOther)
                {
                    bool? given = null;
                    foreach(var signal in At(pin))
                    {
                        given = signal.Kind == 'T' ? Chip.Timers.GetValueOrDefault(signal.Unit)?.Output(signal.Channel, signal.Role == 'N')
                            // What its bus does there is made in Rust.
                            : signal.Kind == 'U' && signal.Role == 'T' || signal.Kind == 'S' && Chip.Spis[signal.Unit - 1]?.Drives(signal.Role) == true ? true : (bool?)null;
                        if(given != null)
                        {
                            break;
                        }
                    }
                    if(given == null)
                    {
                        continue;
                    }
                    level = given.Value;
                }
                driven |= isOpen && level ? 0 : bit;
                high |= level && !isOpen ? bit : 0;
            }
            return (driven, high, up, down);
        }

        private readonly bool isOld;
        private readonly ILookup<int, (int function, Signal signal)> signals;
        private readonly Dictionary<string, int[]> keys = new Dictionary<string, int[]>();
    }

    // The interrupts of pins (EXTI), and which port each is of (AFIO, SYSCFG).
    public class Lines : Part
    {
        public Lines(Chip chip) : base(chip, chip.Family == "f4" ? 0x40013C00ul : chip.Family == "g0" ? 0x40021800ul : chip.IsLarge ? 0x58000000ul : 0x40010400ul)
        {
            isNew = chip.Family == "g0";
            // As the chip comes out of its reset only the program's own clock
            // for this is missing, and programs forget it on the chip too.
            select = new Choice(chip, chip.Family == "f4" ? 0x40013800ul : chip.IsLarge ? 0x58000400ul : 0x40010000ul, chip.Family == "f4" ? 0x44 : isNew ? 0x40 : chip.Family == "l0" ? 0x34 : chip.IsWide ? 0x60 : chip.IsLarge ? 0xF4 : 0x18, chip.Family == "f4" ? 14 : chip.IsLarge ? 1 : 0);
        }

        // SYSCFG_CFGR1
        public uint Choice0 => select.R[0];

        // AFIO_MAPR
        public uint Map => select.R[1];

        private (int mask, int rising, int falling, int by, int pending) Places => isNew ? (0x20, 0, 1, 2, -1) : Chip.IsLarge ? (0x20, 0, 1, 2, 0x22) : (0, 2, 3, 4, 5);

        public void Edge(int pin, bool rises)
        {
            var line = pin % 16;
            var port = isNew ? R[(0x60 + line / 4 * 4) / 4] >> 8 * (line % 4) & 0xff : select.R[2 + line / 4] >> 4 * (line % 4) & 15;
            var bit = 1u << line;
            // An L0 has its port H where its sixth would be.
            if(port != (Chip.Family == "l0" && pin / 16 == 7 ? 5 : pin / 16) || ((rises ? R[Places.rising] : R[Places.falling]) & bit) == 0)
            {
                return;
            }
            Raise(bit, rises);
        }

        private void Raise(uint bits, bool rises)
        {
            if(isNew)
            {
                R[rises ? 3 : 4] |= bits;
            }
            else
            {
                R[Places.pending] |= bits & (R[Places.mask] | R[Places.mask + 1]);
            }
            Update();
        }

        private void Update()
        {
            var active = (isNew ? R[3] | R[4] : R[Places.pending]) & R[Places.mask];
            void Set(int number, uint lines) => Chip.Interrupt(this, number, (active & lines) != 0);
            if(Chip.IsSmall)
            {
                Set(5, 3);
                Set(6, 0xC);
                Set(7, 0xFFF0);
                return;
            }
            for(var line = 0; line < 5; line++)
            {
                Set(6 + line, 1u << line);
            }
            Set(23, 0x3E0);
            Set(40, 0xFC00);
        }

        protected override void Write(int at, uint value, int width)
        {
            var cleared = isNew ? at == 0xC || at == 0x10 : at == 4 * Places.pending;
            if(cleared)
            {
                R[at / 4] &= ~value;
            }
            else
            {
                base.Write(at, value, width);
                if(at == 4 * Places.by)
                {
                    Raise(value & 0xffff, true);
                    R[at / 4] = 0;
                }
            }
            Update();
        }

        public override void Reset()
        {
            base.Reset();
            if(Chip.Exti == this)
            {
                Update();
            }
        }

        private class Choice : Part
        {
            public Choice(Chip chip, ulong at, int enable, int bit) : base(chip, at, enable, bit)
            {
            }
        }

        private readonly bool isNew;
        private readonly Choice select;
    }

    // Something that speaks over wires.
    public abstract class Bus : Part
    {
        protected Bus(Chip chip, int unit, ulong at, int enable, int bit) : base(chip, at, enable, bit)
        {
            Unit = unit;
        }

        // How long a bit takes, 0 when it is off, and how it is set up.
        public abstract (uint bit, byte flags, byte bits) State { get; }

        // It answers, and another one leads.
        public virtual bool IsDevice => false;
        // Of I2C its second address, and of SPI none: it has a pin there.
        public virtual byte? Second => 0;

        protected static uint Bit(ulong hertz) => (uint)Math.Clamp(1000000000000ul / Math.Max(1, hertz), 1, uint.MaxValue);

        protected readonly int Unit;
    }

    // A serial port (USART), of the older kind with SR and DR and of the newer one.
    public class Uart : Bus
    {
        public Uart(Chip chip, int unit, ulong at, int enable, int bit, bool isFast, int irq, bool isNew) : base(chip, unit, at, enable, bit)
        {
            (this.isFast, this.irq, this.isNew) = (isFast, irq, isNew);
            (cr1, cr2, cr3, brr) = isNew ? (0, 1, 2, 3) : (3, 4, 5, 2);
            chip.Dma.Wants[$"U{unit}T"] = () => (R[cr3] & 0x80) != 0 && Sends && held == null;
            chip.Dma.Wants[$"U{unit}R"] = () => (R[cr3] & 0x40) != 0 && isFull;
            Reset();
        }

        private bool IsEnabled => (R[cr1] & (isNew ? 1u : 1u << 13)) != 0;
        private bool Sends => IsEnabled && (R[cr1] & 8) != 0;
        private bool Hears => IsEnabled && (R[cr1] & 4) != 0;
        private bool HasParity => (R[cr1] & 1u << 10) != 0;
        private int Data => ((R[cr1] & 1u << 12) != 0 ? 9 : isNew && (R[cr1] & 1u << 28) != 0 ? 7 : 8) - (HasParity ? 1 : 0);
        private bool HasTwoStops => (R[cr2] >> 12 & 3) >= 2;

        private ulong Hertz
        {
            get
            {
                var from = isFast ? Chip.Clock.Bus2 : Chip.Clock.Bus1;
                if(Chip.IsLarge)
                {
                    from = Chip.Clock.Chosen('U', Unit);
                }
                else if(isNew && (Unit <= 3 || Chip.Family != "f0" && Chip.Family != "g0"))
                {
                    // Some can go by another clock: CCIPR, or CFGR3 of an F0.
                    var f0 = Chip.Family == "f0";
                    var code = f0 ? Chip.Clock.R[0xC] >> (Unit == 1 ? 0 : 14 + 2 * (Unit - 1)) & 3 : Chip.Clock.Choice(Unit == LowPower ? 10 : 2 * (Unit - 1));
                    from = code == 1 ? Chip.Clock.System : code == (f0 ? 3 : 2) ? Chip.Clock.Inner : code == 0 ? from : 32768;
                }
                if(isNew && Chip.Family != "f0" && Chip.Family[0] != 'l')
                {
                    from /= new ulong[] { 1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256, 1, 1, 1, 1 }[R[0xB] & 15];
                }
                if(Unit == LowPower && (Chip.IsSmall || Chip.IsWide || Chip.IsLarge))
                {
                    return 256 * from / Math.Max(1, R[brr] & 0xfffff);
                }
                var eight = (R[cr1] & 1u << 15) != 0;
                var by = R[brr] & 0xffff;
                if(eight)
                {
                    by = isNew ? by & 0xfff0 | (by & 7) << 1 : (by & 0xfff0) + 2 * (by & 7);
                    return by == 0 ? 0 : 2 * from / by;
                }
                return by == 0 ? 0 : from / by;
            }
        }

        public override (uint bit, byte flags, byte bits) State
        {
            get
            {
                if(!IsOn || !IsEnabled || Hertz == 0)
                {
                    return default;
                }
                var flags = (Sends ? 1 : 0) | (Hears ? 2 : 0) | (HasParity ? 4 : 0) | ((R[cr1] & 0x200) != 0 ? 8 : 0) | (HasTwoStops ? 16 : 0);
                return (Bit(Hertz), (byte)flags, (byte)Data);
            }
        }

        private ulong Frame => Bit(Math.Max(1, Hertz)) * (ulong)(1 + Data + (HasParity ? 1 : 0) + (HasTwoStops ? 2 : 1));

        private const uint Overrun = 8, Idle = 0x10, Full = 0x20, Complete = 0x40, Empty = 0x80;

        private uint Status => (isLost ? Overrun : 0) | (isIdle ? Idle : 0) | (isFull ? Full : 0) | (isComplete ? Complete : 0) | (held == null ? Empty : 0)
            | (isNew ? (Sends ? 1u << 21 : 0) | (Hears ? 1u << 22 : 0) | (moving != null ? 1u << 16 : 0) : 0);

        private void Update()
        {
            var control = R[cr1];
            var status = Status;
            // Their bits are at the same places in both registers.
            var active = (status & control & (Idle | Complete | Empty)) != 0 || (control & Full) != 0 && (status & (Full | Overrun)) != 0
                || (R[cr3] & 1) != 0 && (status & Overrun) != 0
                // By the filling of its FIFO, which here has one byte.
                || isNew && ((R[cr3] & 1u << 28) != 0 && isFull || (R[cr3] & 1u << 23) != 0 && (status & Empty) != 0);
            Chip.Interrupt(this, irq, active && IsEnabled);
        }

        protected override bool IsNarrow(int at) => at == (isNew ? 0x28 : 4);

        protected override uint Read(int at, int width)
        {
            if(at == (isNew ? 0x1C : 0))
            {
                hasSeen = true;
                return Status;
            }
            if(at == (isNew ? 0x24 : 4))
            {
                isFull = false;
                if(!isNew && hasSeen)
                {
                    isLost = isIdle = false;
                    hasSeen = false;
                }
                Update();
                return heard;
            }
            return base.Read(at, width);
        }

        protected override void Write(int at, uint value, int width)
        {
            if(at == (isNew ? 0x28 : 4))
            {
                isComplete = false;
                held = (ushort)(value & 0x1ff);
                Next();
            }
            else if(at == 0 && !isNew)
            {
                isComplete &= (value & Complete) != 0;
                isFull &= (value & Full) != 0;
            }
            else if(at == 0x20 && isNew)
            {
                isLost &= (value & Overrun) == 0;
                isIdle &= (value & Idle) == 0;
                isComplete &= (value & Complete) == 0;
            }
            else if(at == 0x18 && isNew)
            {
                isFull &= (value & 8) == 0;
                held = (value & 16) != 0 ? null : held;
            }
            else if(at != (isNew ? 0x1C : -1) && at != (isNew ? 0x24 : -1))
            {
                base.Write(at, value, width);
                Next();
            }
            Update();
            Kick();
        }

        private void Kick()
        {
            if((R[cr3] & 0xC0) != 0)
            {
                Chip.Dma.Ask($"U{Unit}T");
                Chip.Dma.Ask($"U{Unit}R");
            }
        }

        private void Next()
        {
            if(moving != null || held == null || !Sends || Hertz == 0)
            {
                return;
            }
            Chip.Say('U', Unit - 1, held.Value);
            held = null;
            moving = Chip.After(Frame, () =>
            {
                moving = null;
                isComplete = held == null;
                Next();
                Update();
                Kick();
            });
        }

        // A byte has come in.
        public void Hear(byte value)
        {
            if(!IsOn || !Hears)
            {
                return;
            }
            if(isFull)
            {
                isLost = true;
            }
            else
            {
                (heard, isFull) = (value, true);
            }
            Chip.Cancel(ref quiet);
            quiet = Chip.After(Frame, () =>
            {
                quiet = null;
                isIdle = true;
                Update();
            });
            Update();
            Kick();
        }

        public override void Reset()
        {
            base.Reset();
            (isComplete, isFull, isLost, isIdle, held, hasSeen) = (true, false, false, false, null, false);
            Chip.Cancel(ref moving);
            Chip.Cancel(ref quiet);
            Chip.Interrupt(this, irq, false);
        }

        // The number that we have for LPUART1.
        private const int LowPower = 9;
        private readonly int cr1, cr2, cr3, brr;
        private readonly bool isFast, isNew;
        private readonly int irq;
        private bool isComplete, isFull, isLost, isIdle, hasSeen;
        private byte heard;
        private ushort? held;
        private Alarm moving, quiet;
    }

    public abstract class SpiBase : Bus
    {
        protected SpiBase(Chip chip, int unit, ulong at, int enable, int bit) : base(chip, unit, at, enable, bit)
        {
        }

        public abstract bool Drives(char role);
        // As a device: 0 when the word that it had is on its way, 2 when there
        // was none, and 1 when the controller has given up.
        public abstract void Begins(int what);
        // The word is through.
        public abstract void Hear(ushort value);
    }

    // SPI of the H7: it counts the words of a transfer, and has room for sixteen
    // bytes each way.
    public class LargeSpi : SpiBase
    {
        public LargeSpi(Chip chip, int unit, ulong at, int enable, int bit, int irq) : base(chip, unit, at, enable, bit)
        {
            this.irq = irq;
            chip.Dma.Wants[$"S{unit}T"] = () => (R[2] & 0x8000) != 0 && IsEnabled && HasRoom;
            chip.Dma.Wants[$"S{unit}R"] = () => (R[2] & 0x4000) != 0 && (IsFull || (flags & End) != 0 && input.Count > 0);
            Reset();
        }

        private const uint End = 8, Loaded = 0x10, Under = 0x20, Lost = 0x40, Held = 0x800, Start = 0x200;

        private bool IsEnabled => (R[0] & 1) != 0;
        private int Bits => (int)(R[2] & 31) + 1;
        // Of a word in bytes, and how many there is room for.
        private int Each => Bits > 16 ? 4 : Bits > 8 ? 2 : 1;
        private int Room => 16 / Each;
        private int Least => Math.Min((int)(R[2] >> 5 & 15) + 1, Room);
        private uint Size => R[1] & 0xffff;
        private uint Way => R[3] >> 17 & 3;
        private bool Sends => Way == 0 || Way == 1 || Way == 3 && (R[0] & 0x800) != 0;
        private bool Hears => Way == 0 || Way == 2 || Way == 3 && (R[0] & 0x800) == 0;
        private bool HasRoom => Sends && output.Count + Least <= Room && (Size == 0 || loaded < Size);
        private bool IsFull => input.Count >= Least;
        public override bool IsDevice => (R[3] & 1u << 22) == 0;
        public override byte? Second => IsDevice && (R[3] & 1u << 26) == 0 ? null : (byte)255;
        public override bool Drives(char role) => role != 'N' && (role == 'I' ? IsDevice && IsOn && IsEnabled : !IsDevice);

        public override (uint bit, byte flags, byte bits) State
        {
            get
            {
                var hertz = Chip.Clock.Chosen('S', Unit);
                if(!IsOn || !IsEnabled || hertz == 0 && !IsDevice)
                {
                    return default;
                }
                var flags = 1 | ((R[3] & 1u << 25) != 0 ? 2 : 0) | ((R[3] & 1u << 24) != 0 ? 4 : 0) | ((R[3] & 1u << 23) != 0 ? 8 : 0)
                    | (IsDevice ? 16 : 0) | (IsDevice && (R[3] & 1u << 26) != 0 && (R[0] & 0x1000) == 0 ? 32 : 0);
                return (Bit(hertz >> (int)(R[2] >> 28 & 7) + 1), (byte)flags, (byte)Bits);
            }
        }

        private uint Status => (IsFull ? 1u : 0) | (HasRoom ? 2u : 0) | (IsFull && HasRoom ? 4u : 0) | flags
            | ((Size != 0 ? (flags & End) != 0 || !IsEnabled : output.Count == 0 && !isBusy) ? 0x1000u : 0)
            | (uint)(input.Count % (4 / Each)) << 13 | (input.Count * Each >= 4 ? 0x8000u : 0) | (Size > done ? Size - done : 0) << 16;

        private void Update()
        {
            var status = Status;
            Chip.Interrupt(this, irq, (status & R[4] & 0x7ff) != 0 || (R[4] & End) != 0 && (status & Held) != 0);
        }

        protected override bool IsNarrow(int at) => at == 0x20 || at == 0x30;

        protected override uint Read(int at, int width)
        {
            if(at == 0x14)
            {
                return Status;
            }
            if(at != 0x30)
            {
                return base.Read(at, width);
            }
            var value = 0u;
            for(var n = 0; n < Math.Max(1, width / Each) && input.Count > 0; n++)
            {
                value |= (uint)input.Dequeue() << 8 * Each * n;
            }
            Next();
            Update();
            return value;
        }

        protected override void Write(int at, uint value, int width)
        {
            switch(at)
            {
            case 0x20:
                for(var n = 0; n < Math.Max(1, width / Each) && output.Count < Room; n++)
                {
                    output.Enqueue((ushort)(value >> 8 * Each * n & (1u << Math.Min(Bits, 16)) - 1));
                    loaded++;
                }
                flags |= Size != 0 && loaded >= Size ? Loaded : 0;
                break;
            case 0x18:
                flags &= ~value;
                break;
            case 0x14:
                break;
            case 0:
                var goes = R[0] & Start;
                R[0] = value & ~0x600u | goes;
                if((value & 1) == 0)
                {
                    Clear();
                    break;
                }
                if((value & Start) != 0 && !IsDevice)
                {
                    R[0] |= Start;
                }
                isHeld = (value & 0x400) != 0 && (R[0] & Start) != 0;
                break;
            default:
                base.Write(at, value, width);
                if(at == 4)
                {
                    done = loaded = 0;
                }
                if(at == 8 && Bits > 16)
                {
                    Chip.Stop($"SPI{Unit} is to send words of {Bits} bits, and the simulation knows those of up to 16");
                }
                break;
            }
            Next();
            Update();
            Kick();
        }

        private void Kick()
        {
            if((R[2] & 0xC000) != 0)
            {
                Chip.Dma.Ask($"S{Unit}R");
                Chip.Dma.Ask($"S{Unit}T");
            }
        }

        private void Next()
        {
            if(!IsEnabled || isBusy && !IsDevice)
            {
                return;
            }
            if(IsDevice)
            {
                if(!isReady && output.Count > 0)
                {
                    // It waits for the controller's clock.
                    isReady = true;
                    Chip.Say('Y', Unit - 1, output.Peek(), 1);
                }
                return;
            }
            if(isHeld)
            {
                isHeld = false;
                R[0] &= ~Start;
                flags |= Held;
                return;
            }
            if((R[0] & Start) == 0 || Hears && input.Count >= Room)
            {
                return;
            }
            if(!Sends || output.Count > 0)
            {
                isBusy = true;
                Chip.Say('X', Unit - 1, Sends ? output.Dequeue() : (ushort)0xffff);
            }
        }

        public override void Begins(int what)
        {
            if(!IsDevice || !IsEnabled)
            {
                return;
            }
            isBusy = what != 1;
            flags |= what == 2 ? Under : 0;
            if(what == 0 && isReady)
            {
                isReady = false;
                output.Dequeue();
            }
            Next();
            Update();
            Kick();
        }

        public override void Hear(ushort value)
        {
            if(!IsEnabled || !isBusy && !IsDevice)
            {
                return;
            }
            isBusy = false;
            if(Hears && input.Count >= Room)
            {
                flags |= Lost;
            }
            else if(Hears)
            {
                input.Enqueue(value);
            }
            done++;
            if(Size != 0 && done == Size)
            {
                flags |= End | Loaded;
                R[0] &= ~Start;
            }
            // What it has come in with makes room before the next goes out.
            Update();
            Kick();
            Next();
            Update();
        }

        private void Clear()
        {
            output.Clear();
            input.Clear();
            (isBusy, isReady, isHeld) = (false, false, false);
            (loaded, done) = (0, 0);
            R[0] &= ~Start;
        }

        public override void Reset()
        {
            base.Reset();
            R[2] = 0x00070007;
            Clear();
            flags = 0;
            Chip.Interrupt(this, irq, false);
        }

        private readonly int irq;
        private readonly Queue<ushort> output = new Queue<ushort>(), input = new Queue<ushort>();
        private uint flags, loaded, done;
        private bool isBusy, isReady, isHeld;
    }

    // SPI. The newer chips have room for four bytes each way,
    // and words of other lengths than 8 and 16 bits.
    public class Spi : SpiBase
    {
        public Spi(Chip chip, int unit, ulong at, int enable, int bit, bool isFast, int irq) : base(chip, unit, at, enable, bit)
        {
            (this.isFast, this.irq) = (isFast, irq);
            isNew = chip.Family == "f0" || chip.Family == "g0" || chip.IsWide;
            chip.Dma.Wants[$"S{unit}T"] = () => (R[1] & 2) != 0 && IsEnabled && HasRoom;
            chip.Dma.Wants[$"S{unit}R"] = () => (R[1] & 1) != 0 && IsFull;
            Reset();
        }

        private bool IsEnabled => (R[0] & 0x40) != 0;
        private int Bits => isNew ? Math.Max(4, (int)(R[1] >> 8 & 15) + 1) : (R[0] & 0x800) != 0 ? 16 : 8;
        private int Wide => Bits > 8 ? 2 : 1;
        private bool HasRoom => isNew ? output.Count <= 2 : output.Count == 0;
        private bool IsFull => input.Count >= (isNew ? (R[1] & 0x1000) != 0 ? 1 : 2 : Wide);
        private bool OnlyHears => (R[0] & 0x400) != 0 || (R[0] & 0xC000) == 0x8000;

        public override (uint bit, byte flags, byte bits) State
        {
            get
            {
                if(!IsOn || !IsEnabled)
                {
                    return default;
                }
                var hertz = (isFast ? Chip.Clock.Bus2 : Chip.Clock.Bus1) >> (int)(R[0] >> 3 & 7) + 1;
                var flags = 1 | ((R[0] & 2) != 0 ? 2 : 0) | ((R[0] & 1) != 0 ? 4 : 0) | ((R[0] & 0x80) != 0 ? 8 : 0)
                    | (IsDevice ? 16 : 0) | (IsDevice && (R[0] & 0x300) == 0x200 ? 32 : 0);
                return (Bit(hertz), (byte)flags, (byte)Bits);
            }
        }

        public override bool IsDevice => (R[0] & 4) == 0;
        public override bool Drives(char role) => role != 'N' && (role == 'I' ? IsDevice && IsOn && IsEnabled : !IsDevice);
        // Without one its program says whether it is selected.
        public override byte? Second => IsDevice && (R[0] & 0x200) == 0 ? null : (byte)255;

        private uint Status
        {
            get
            {
                uint Level(int count) => count == 0 ? 0u : count == 1 ? 1u : count < 4 ? 2u : 3u;
                return (IsFull ? 1u : 0) | (HasRoom ? 2u : 0) | (isLost ? 0x40u : 0) | (isBusy || output.Count > 0 && IsEnabled && !IsDevice ? 0x80u : 0)
                    | (isNew ? Level(input.Count) << 9 | Level(output.Count) << 11 : 0);
            }
        }

        private void Update()
        {
            var status = Status;
            Chip.Interrupt(this, irq, (R[1] & 0x40) != 0 && (status & 1) != 0 || (R[1] & 0x80) != 0 && (status & 2) != 0 || (R[1] & 0x20) != 0 && isLost);
        }

        protected override bool IsNarrow(int at) => at == 0xC;

        protected override uint Read(int at, int width)
        {
            if(at == 8)
            {
                var status = Status;
                isLost &= !hasRead;
                hasRead = false;
                return status;
            }
            if(at != 0xC)
            {
                return base.Read(at, width);
            }
            var value = 0u;
            var count = isNew ? width == 1 ? 1 : 2 : Wide;
            for(var n = 0; n < count && input.Count > 0; n++)
            {
                value |= (uint)input.Dequeue() << 8 * n;
            }
            hasRead = true;
            Next();
            Update();
            return value;
        }

        protected override void Write(int at, uint value, int width)
        {
            if(at == 0xC)
            {
                var count = isNew ? width == 1 ? 1 : 2 : Wide;
                for(var n = 0; n < count && output.Count < 4; n++)
                {
                    output.Enqueue((byte)(value >> 8 * n));
                }
            }
            else if(at != 8)
            {
                base.Write(at, value, width);
                if(at == 0 && !IsEnabled)
                {
                    (isBusy, isReady) = (false, false);
                }
            }
            Next();
            Update();
            Kick();
        }

        private void Kick()
        {
            if((R[1] & 3) != 0)
            {
                Chip.Dma.Ask($"S{Unit}R");
                Chip.Dma.Ask($"S{Unit}T");
            }
        }

        private void Next()
        {
            if(IsDevice && IsEnabled && !isReady && output.Count >= Wide)
            {
                // It waits for the controller's clock.
                isReady = true;
                Chip.Say('Y', Unit - 1, Front(), 1);
            }
            if(isBusy || !IsEnabled || IsDevice)
            {
                return;
            }
            if(OnlyHears && input.Count + Wide <= (isNew ? 4 : Wide))
            {
                isBusy = true;
                Chip.Say('X', Unit - 1, 0xffff);
            }
            else if(!OnlyHears && output.Count >= Wide)
            {
                var word = Front();
                Drop();
                isBusy = true;
                Chip.Say('X', Unit - 1, word);
            }
        }

        private ushort Front() => (ushort)(((uint)output.Peek() | (Wide == 2 ? (uint)output.ElementAt(1) << 8 : 0)) & (1u << Bits) - 1);

        private void Drop()
        {
            for(var n = 0; n < Wide && output.Count > 0; n++)
            {
                output.Dequeue();
            }
        }

        public override void Begins(int what)
        {
            if(!IsDevice || !IsEnabled)
            {
                return;
            }
            isBusy = what != 1;
            if(what == 0 && isReady)
            {
                isReady = false;
                Drop();
            }
            Next();
            Update();
            Kick();
        }

        public override void Hear(ushort value)
        {
            if(!isBusy && !(IsDevice && IsEnabled))
            {
                return;
            }
            isBusy = false;
            if((R[0] & 0xC000) != 0xC000)
            {
                if(input.Count + Wide > (isNew ? 4 : Wide))
                {
                    isLost = true;
                }
                else
                {
                    input.Enqueue((byte)value);
                    if(Wide == 2)
                    {
                        input.Enqueue((byte)(value >> 8));
                    }
                }
            }
            // What it has come in with makes room before the next goes out.
            Update();
            Kick();
            Next();
            Update();
        }

        public override void Reset()
        {
            base.Reset();
            R[1] = isNew ? 0x700u : 0;
            output.Clear();
            input.Clear();
            (isBusy, isLost, hasRead, isReady) = (false, false, false, false);
            Chip.Interrupt(this, irq, false);
        }

        private readonly bool isFast, isNew;
        private readonly int irq;
        private readonly Queue<byte> output = new Queue<byte>(), input = new Queue<byte>();
        private bool isBusy, isLost, hasRead, isReady;
    }

    public abstract class I2cBase : Bus
    {
        protected I2cBase(Chip chip, int unit, ulong at, int enable, int bit, int irq, int errors) : base(chip, unit, at, enable, bit)
        {
            (this.irq, this.errors) = (irq, errors);
        }

        // What the last part has given: 0 for good, 1 for no acknowledge, 2 for a
        // bus that is another's.
        public abstract void Hear(int result, byte value);

        // As a device: 'C' it is called at an address, for a read if the last bit
        // is set, 'B' a byte has come, 'L' one that it has refused, 'K' the
        // controller has taken one and wants another, 'N' that was the last, 'P' a
        // stop, or with 1 a start anew.
        public abstract void Called(char what, int value);

        // Lets the clock go, in a read with this byte.
        protected void Release(byte value = 0)
        {
            waits = false;
            Chip.Say('D', Unit - 1, value, 'G');
        }

        protected void Do(char part, uint value = 0)
        {
            doing = part;
            Chip.Say('T', Unit - 1, (ushort)value, part);
        }

        protected char doing;
        // What it is as a device: 1 when it takes bytes, 2 when it gives them. And
        // whether the clock waits for it.
        protected int serves;
        protected bool waits;
        protected readonly int irq, errors;
    }

    // I2C of the F1 and F4.
    public class OldI2c : I2cBase
    {
        public OldI2c(Chip chip, int unit, ulong at, int enable, int bit, int irq, int errors) : base(chip, unit, at, enable, bit, irq, errors)
        {
            chip.Dma.Wants[$"I{unit}T"] = () => (R[1] & 0x800) != 0 && (isOurs && isWriting && hasAddress || serves == 2) && !isAddressed && held == null;
            chip.Dma.Wants[$"I{unit}R"] = () => (R[1] & 0x800) != 0 && full != null;
            Reset();
        }

        public override (uint bit, byte flags, byte bits) State
        {
            get
            {
                var clock = R[7];
                var times = (clock & 0x8000) == 0 ? 2u : (clock & 0x4000) == 0 ? 3u : 25u;
                var by = times * (clock & 0xfff);
                return !IsOn || (R[0] & 1) == 0 || by == 0 && !IsListening ? default
                    : (Bit(Chip.Clock.Bus1 / Math.Max(1, by)), (byte)(IsListening ? 3 : 1), First == 0 ? (byte)255 : First);
            }
        }

        private byte First => (byte)(R[2] >> 1 & 127);
        public override byte? Second => (R[3] & 1) != 0 ? (byte)(R[3] >> 1 & 127) : (byte)0;
        private bool IsListening => (R[0] & Acknowledge) != 0 && (First != 0 || Second != 0) && !isOurs && doing == 0;

        private const uint Start = 0x100, Stop = 0x200, Acknowledge = 0x400, Next_ = 0x800;

        private uint Status => (isStarted ? 1u : 0) | (isAddressed ? 2u : 0) | (isFinished ? 4u : 0) | (full != null ? 0x40u : 0)
            | ((isOurs && isWriting && hasAddress || serves == 2) && !isAddressed && held == null ? 0x80u : 0) | (isStopped ? 0x10u : 0) | failures;

        private void Update()
        {
            var status = Status;
            var active = (R[1] & 0x200) != 0 && ((status & 0x17) != 0 || (R[1] & 0x400) != 0 && (status & 0xC0) != 0);
            Chip.Interrupt((this, 0), irq, active);
            Chip.Interrupt((this, 1), errors, (R[1] & 0x100) != 0 && failures != 0);
            if((R[1] & 0x800) != 0)
            {
                Chip.Dma.Ask($"I{Unit}T");
                Chip.Dma.Ask($"I{Unit}R");
            }
        }

        protected override uint Read(int at, int width)
        {
            switch(at)
            {
            case 0x10:
                {
                    var value = full ?? 0;
                    full = null;
                    if(shifted != null)
                    {
                        (full, shifted) = (shifted, null);
                    }
                    isFinished = false;
                    Go();
                    Update();
                    return value;
                }
            case 0x14:
                hasSeen = true;
                return Status;
            case 0x18:
                {
                    var value = (isOurs ? 1u : 0) | (isOurs || doing != 0 || serves != 0 ? 2u : 0) | (isOurs && isWriting || serves == 2 ? 4u : 0)
                        | (isSecond ? 0x80u : 0);
                    if(isAddressed && hasSeen)
                    {
                        isAddressed = false;
                        Go();
                        Update();
                    }
                    return value;
                }
            default:
                return base.Read(at, width);
            }
        }

        protected override uint Kept(int at) => at == 0x14 ? 0xffff : at == 0x10 ? 0 : base.Kept(at);

        protected override void Write(int at, uint value, int width)
        {
            switch(at)
            {
            case 0:
                if((value & 0x8000) != 0)
                {
                    Reset();
                    R[0] = value;
                    return;
                }
                R[0] = value;
                isStopped &= !hasSeen;
                if((value & 1) == 0)
                {
                    Forget();
                }
                // A byte that is being read is acknowledged at its end.
                else if(doing == 'R')
                {
                    Chip.Say('T', Unit - 1, (ushort)(IsTaken ? 1 : 0), 'K');
                }
                Go();
                break;
            case 0x10:
                isFinished = false;
                if(isStarted)
                {
                    isStarted = false;
                    isWriting = (value & 1) == 0;
                    Do('W', value & 0xff);
                    isAddress = true;
                }
                else
                {
                    held = (byte)value;
                    Go();
                }
                break;
            case 0x14:
                failures &= value;
                break;
            case 0x18:
                break;
            default:
                base.Write(at, value, width);
                break;
            }
            Update();
        }

        // With POS the bit speaks of the byte after this one.
        private bool IsTaken => (R[0] & Next_) != 0 && isFirst || (R[0] & Acknowledge) != 0 && !IsLast;

        // With LAST the DMA says it: that which it is still to have.
        private bool IsLast => (R[1] & 0x1800) == 0x1800 && Chip.Dma.Left($"I{Unit}R") <= (full != null ? 2 : 1);

        // Does what comes next, when nothing is being done.
        private void Go()
        {
            if(serves != 0)
            {
                if(waits && !isAddressed && serves == 1 && shifted == null)
                {
                    Release();
                }
                else if(waits && !isAddressed && serves == 2 && held != null)
                {
                    var next = held.Value;
                    (held, isFinished) = (null, false);
                    Release(next);
                }
                return;
            }
            if(doing != 0 || (R[0] & 1) == 0)
            {
                return;
            }
            if((R[0] & Start) != 0 && !isAddressed)
            {
                // It comes after the byte that is on its way: what waits behind that
                // is lost. ST's drivers put one there to have quiet.
                held = null;
                Do('S');
                return;
            }
            if((R[0] & Stop) != 0 && isOurs && !isAddressed)
            {
                held = null;
                Do('P');
                return;
            }
            if(isOurs && hasAddress && !isAddressed && isWriting && held != null)
            {
                var value = held.Value;
                held = null;
                isFinished = false;
                Do('W', value);
                return;
            }
            if(isOurs && hasAddress && !isAddressed && !isWriting && shifted == null && !isOver)
            {
                // One can wait behind that which the program has not read.
                Do('R', IsTaken ? 1u : 0);
            }
        }

        public override void Hear(int result, byte value)
        {
            var did = doing;
            doing = '\0';
            if(result == 2)
            {
                failures |= 0x200;
                Forget();
                Update();
                return;
            }
            switch(did)
            {
            case 'S':
                R[0] &= ~Start;
                (isOurs, isStarted, hasAddress, isOver, isFinished) = (true, true, false, false, false);
                isFirst = true;
                break;
            case 'W' when isAddress:
                isAddress = false;
                if(result == 1)
                {
                    failures |= 0x400;
                }
                else
                {
                    (hasAddress, isAddressed, hasSeen) = (true, true, false);
                }
                break;
            case 'W':
                failures |= result == 1 ? 0x400u : 0;
                isFinished = held == null && result == 0;
                break;
            case 'R':
                isOver = !IsTaken;
                isFirst = false;
                if(full == null)
                {
                    full = value;
                }
                else
                {
                    shifted = value;
                    isFinished = true;
                }
                break;
            case 'P':
                R[0] &= ~Stop;
                (isOurs, hasAddress, isStarted, isFinished) = (false, false, false, false);
                break;
            }
            Update();
            Go();
            Update();
        }

        public override void Called(char what, int value)
        {
            if((R[0] & 1) == 0)
            {
                return;
            }
            waits = what == 'C' || what == 'B' || what == 'K';
            var was = serves;
            switch(what)
            {
            case 'C':
                serves = 1 + (value & 1);
                (isAddressed, hasSeen, isFinished, held) = (true, false, false, null);
                isSecond = value >> 8 != First;
                break;
            case 'B':
            case 'L':
                if(full == null)
                {
                    full = (byte)value;
                }
                else
                {
                    (shifted, isFinished) = ((byte)value, true);
                }
                break;
            case 'K':
                isFinished = held == null;
                break;
            case 'N':
                failures |= 0x400;
                serves = 0;
                break;
            default:
                (serves, held, isFinished) = (0, null, shifted != null);
                // Not after a refusal, by the manual.
                isStopped = value == 0 && was != 0;
                hasSeen = false;
                break;
            }
            Go();
            Update();
        }

        private void Forget()
        {
            if(doing != 0 || isOurs || serves != 0)
            {
                Chip.Say('T', Unit - 1, 0, 'X');
            }
            doing = '\0';
            (serves, waits, isStopped, isSecond) = (0, false, false, false);
            (isOurs, isStarted, isAddress, isAddressed, hasAddress, isFinished, isOver) = (false, false, false, false, false, false, false);
            (full, shifted, held) = (null, null, null);
        }

        public override void Reset()
        {
            base.Reset();
            Forget();
            failures = 0;
            Chip.Interrupt((this, 0), irq, false);
            Chip.Interrupt((this, 1), errors, false);
        }

        private bool isOurs, isWriting, isStarted, isAddress, isAddressed, hasAddress, isFinished, isOver, isFirst, hasSeen, isStopped, isSecond;
        private uint failures;
        private byte? full, shifted, held;
    }

    // I2C of all but the F1 and F4.
    public class NewI2c : I2cBase
    {
        public NewI2c(Chip chip, int unit, ulong at, int enable, int bit, int irq, int errors) : base(chip, unit, at, enable, bit, irq, errors)
        {
            chip.Dma.Wants[$"I{unit}T"] = () => (R[0] & 0x4000) != 0 && IsAsking;
            chip.Dma.Wants[$"I{unit}R"] = () => (R[0] & 0x8000) != 0 && full != null;
            Reset();
        }

        private ulong From
        {
            get
            {
                var clock = Chip.Clock;
                if(Chip.IsLarge)
                {
                    return clock.Chosen('I', Unit);
                }
                if(Unit != 1 && Chip.Family != "l0" && !Chip.IsWide)
                {
                    return clock.Bus1;
                }
                if(Chip.Family == "f0")
                {
                    return (clock.R[0xC] & 0x10) != 0 ? clock.System : clock.Inner;
                }
                var code = clock.Choice(12 + 2 * (Unit - 1));
                return code == 1 ? clock.System : code == 2 ? clock.Inner : clock.Bus1;
            }
        }

        public override (uint bit, byte flags, byte bits) State
        {
            get
            {
                if(!IsOn || (R[0] & 1) == 0)
                {
                    return default;
                }
                var timing = R[4];
                if(From == 0)
                {
                    return default;
                }
                // And some clocks to see that the line has risen.
                var by = ((timing & 0xff) + (timing >> 8 & 0xff) + 2) * ((timing >> 28) + 1) + 6;
                return (Bit(From / by), (byte)(IsListening ? 3 : 1), First);
            }
        }

        // An address that there is not, if it has none.
        private byte First => (R[2] & 0x8000) != 0 ? (byte)(R[2] >> 1 & 127) : (byte)255;
        public override byte? Second => (R[3] & 0x8000) != 0 ? (byte)(R[3] >> 1 & 127) : (byte)0;
        // The bit to refuse speaks of the bytes, and not of its address.
        private bool IsListening => !isOurs && doing == 0 && ((R[2] | R[3]) & 0x8000) != 0 && (serves != 1 || (R[1] & 0x8000) == 0);

        private bool IsReading => (R[1] & 0x400) != 0;
        private bool IsAsking => serves == 2 && (flags & 8) == 0 && held == null || isOurs && hasAddress && !IsReading && held == null && left > 0 && doing == 0;

        private uint Status => (held == null ? 1u : 0) | (IsAsking ? 2u : 0) | (full != null ? 4u : 0) | flags
            | (isOurs && hasAddress && left == 0 && doing == 0 && full == null && !isStopping ? (R[1] & 1u << 24) != 0 ? 0x80u : (R[1] & 1u << 25) == 0 ? 0x40u : 0 : 0)
            | (isOurs || doing != 0 || serves != 0 ? 0x8000u : 0) | called;

        private void Update()
        {
            var (status, control) = (Status, R[0]);
            var active = (control & 2) != 0 && (status & 2) != 0 || (control & 4) != 0 && (status & 4) != 0 || (control & 0x10) != 0 && (status & 0x10) != 0 || (control & 8) != 0 && (status & 8) != 0
                || (control & 0x20) != 0 && (status & 0x20) != 0 || (control & 0x40) != 0 && (status & 0xC0) != 0;
            Chip.Interrupt((this, 0), irq, active);
            Chip.Interrupt((this, 1), errors, (control & 0x80) != 0 && (status & 0x700) != 0);
            if((control & 0xC000) != 0)
            {
                Chip.Dma.Ask($"I{Unit}T");
                Chip.Dma.Ask($"I{Unit}R");
            }
        }

        protected override uint Read(int at, int width)
        {
            if(at == 0x18)
            {
                return Status;
            }
            if(at == 0x24)
            {
                var value = full ?? 0;
                (full, waiting) = (waiting, null);
                Go();
                Update();
                return value;
            }
            return base.Read(at, width);
        }

        protected override void Write(int at, uint value, int width)
        {
            switch(at)
            {
            case 0:
                R[0] = value;
                if((value & 1) == 0)
                {
                    Forget();
                    flags = 0;
                }
                break;
            case 4:
                R[1] = value & ~0x6000u;
                if((value & 0x2000) != 0)
                {
                    isStarting = true;
                    left = (int)(value >> 16 & 0xff);
                }
                else if(isOurs && left == 0 && (value >> 16 & 0xff) != 0 && (value & 0x4000) == 0)
                {
                    left = (int)(value >> 16 & 0xff);
                }
                isStopping |= (value & 0x4000) != 0;
                Go();
                break;
            case 0x18:
                held = (value & 1) != 0 ? null : held;
                break;
            case 0x1C:
                flags &= ~value;
                Go();
                break;
            case 0x28:
                held = (byte)value;
                Go();
                break;
            default:
                base.Write(at, value, width);
                break;
            }
            Update();
        }

        private void Go()
        {
            if(serves != 0)
            {
                if(waits && (flags & 8) == 0 && serves == 1 && waiting == null)
                {
                    Release();
                }
                else if(waits && (flags & 8) == 0 && serves == 2 && held != null)
                {
                    var next = held.Value;
                    held = null;
                    Release(next);
                }
                return;
            }
            if(doing != 0 || (R[0] & 1) == 0)
            {
                return;
            }
            if(isStarting)
            {
                isStarting = false;
                Do('S');
            }
            else if(isStopping && isOurs)
            {
                Do('P');
            }
            else if(isOurs && hasAddress && left > 0 && !IsReading && held != null)
            {
                var value = held.Value;
                held = null;
                Do('W', value);
            }
            else if(isOurs && hasAddress && left > 0 && IsReading && full == null)
            {
                Do('R', left > 1 || (R[1] & 1u << 24) != 0 ? 1u : 0);
            }
            else if(isOurs && hasAddress && left == 0 && (R[1] & 3u << 24) == 2u << 24)
            {
                Do('P');
            }
        }

        public override void Hear(int result, byte value)
        {
            var did = doing;
            doing = '\0';
            if(result == 2)
            {
                flags |= 0x200;
                Forget();
                Update();
                return;
            }
            switch(did)
            {
            case 'S':
                (isOurs, hasAddress) = (true, false);
                isAddress = true;
                Do('W', R[1] & 0xfe | (IsReading ? 1u : 0));
                break;
            case 'W' when result == 1:
                // It stops by itself.
                isAddress = false;
                flags |= 0x10;
                (held, left) = (null, 0);
                Do('P');
                break;
            case 'W':
                left -= isAddress ? 0 : 1;
                (isAddress, hasAddress) = (false, true);
                break;
            case 'R':
                left--;
                full = value;
                break;
            case 'P':
                flags |= 0x20;
                (isOurs, hasAddress, isStopping) = (false, false, false);
                break;
            }
            Go();
            Update();
        }

        public override void Called(char what, int value)
        {
            if((R[0] & 1) == 0)
            {
                return;
            }
            waits = what == 'C' || what == 'B' || what == 'K';
            switch(what)
            {
            case 'C':
                serves = 1 + (value & 1);
                called = (uint)(value & 1) << 16 | (uint)(value >> 8) << 17;
                flags |= 8;
                break;
            case 'B':
            case 'L':
                if(full == null)
                {
                    full = (byte)value;
                }
                else
                {
                    waiting = (byte)value;
                }
                R[1] &= what == 'L' ? ~0x8000u : ~0u;
                serves = what == 'L' ? 0 : serves;
                break;
            case 'N':
                flags |= 0x10;
                serves = 0;
                break;
            case 'P':
                serves = 0;
                R[1] &= ~0x8000u;
                flags |= value == 0 ? 0x20u : 0;
                break;
            }
            Go();
            Update();
        }

        private void Forget()
        {
            if(doing != 0 || isOurs || serves != 0)
            {
                Chip.Say('T', Unit - 1, 0, 'X');
            }
            doing = '\0';
            (serves, waits, called, waiting) = (0, false, 0, null);
            (isOurs, hasAddress, isAddress, isStopping, isStarting, left) = (false, false, false, false, false, 0);
            (full, held) = (null, null);
        }

        public override void Reset()
        {
            base.Reset();
            Forget();
            flags = 0;
            Chip.Interrupt((this, 0), irq, false);
            Chip.Interrupt((this, 1), errors, false);
        }

        private bool isOurs, hasAddress, isAddress, isStarting, isStopping;
        private int left;
        private uint flags, called;
        private byte? full, held, waiting;
    }

    // The converter. It samples a pin for as long as the program says, and has the
    // number somewhat later.
    public abstract class AdcBase : Part
    {
        protected AdcBase(Chip chip, ulong at, int enable, int bit, int irq, int size = 0x400) : base(chip, at, enable, bit, size)
        {
            this.irq = irq;
        }

        public void Hear(double volts)
        {
            if(isWaiting)
            {
                isWaiting = false;
                Taken(volts);
            }
        }

        protected abstract ulong Hertz { get; }

        // Measures a channel. What is on a pin is asked for, the chip's own is known.
        protected void Measure(int channel, double cycles, double more, int bits, Action<uint> then)
        {
            ulong Time(double of) => (ulong)(of * 1e12 / Hertz);
            working = Chip.After(Time(cycles), () =>
            {
                working = null;
                done = volts =>
                {
                    var full = (1u << bits) - 1;
                    var value = (uint)Math.Clamp(Math.Floor(volts / Chip.Volts * (full + 1)), 0, full);
                    working = Chip.After(Time(more), () =>
                    {
                        working = null;
                        then(value);
                    });
                };
                if(Own(channel) is double own)
                {
                    Taken(own);
                }
                else if(Pin(channel) is int pin)
                {
                    isWaiting = true;
                    Chip.Measure(this, pin);
                }
                else
                {
                    Taken(0);
                }
            });
        }

        private void Taken(double volts)
        {
            var then = done;
            done = null;
            then?.Invoke(volts);
        }

        protected void Halt()
        {
            Chip.Cancel(ref working);
            if(isWaiting)
            {
                Chip.Forget(this);
            }
            (isWaiting, done) = (false, null);
        }

        // Its temperature is 25 degrees.
        protected abstract double? Own(int channel);

        protected virtual int? Pin(int channel)
        {
            return channel < 8 ? channel : channel < 10 ? 16 + channel - 8 : channel < 16 ? 32 + channel - 10 : (int?)null;
        }

        public override void Reset()
        {
            base.Reset();
            Halt();
            Chip.Interrupt(this, irq, false);
        }

        protected Alarm working;
        protected readonly int irq;
        private bool isWaiting;
        private Action<double> done;
    }

    // Of the F1 and F4: a list of channels in SQR.
    public class OldAdc : AdcBase
    {
        public OldAdc(Chip chip, ulong at, int enable, int bit) : base(chip, at, enable, bit, 18)
        {
            f4 = chip.Family == "f4";
            chip.Dma.Wants["A1"] = () => (R[2] & 0x100) != 0 && isNew;
        }

        private readonly bool f4;

        protected override ulong Hertz => f4 ? Chip.Clock.Bus2 / (2 * ((R[0x304 / 4] >> 16 & 3) + 1)) : Chip.Clock.Bus2 / (2 * ((Chip.Clock.R[1] >> 14 & 3) + 1));

        protected override double? Own(int channel) => channel == (f4 ? 18 : 16) || channel == 16 ? f4 ? 0.76 : 1.43 : channel == 17 ? f4 ? 1.21 : 1.20 : (double?)null;

        private int Channel(int n) => (int)(R[13 - n / 6] >> 5 * (n % 6) & 31);

        private double Cycles(int channel)
        {
            var code = R[channel < 10 ? 4 : 3] >> 3 * (channel % 10) & 7;
            return (f4 ? new[] { 3, 15, 28, 56, 84, 112, 144, 480.0 } : new[] { 1.5, 7.5, 13.5, 28.5, 41.5, 55.5, 71.5, 239.5 })[code];
        }

        private void Begin()
        {
            Halt();
            n = 0;
            R[0] |= 0x10;
            Next();
        }

        private void Next()
        {
            var channel = Channel(n);
            var bits = f4 ? new[] { 12, 10, 8, 6 }[R[1] >> 24 & 3] : 12;
            Measure(channel, Cycles(channel), bits + (f4 ? 0 : 0.5), bits, value =>
            {
                if(isNew && (R[2] & 0x100) != 0)
                {
                    R[0] |= f4 ? 0x20u : 0;
                }
                R[0x13] = (R[2] & 0x800) != 0 ? value << 16 - bits : value;
                isNew = true;
                var count = (R[1] & 0x100) != 0 ? (int)(R[0xB] >> 20 & 15) + 1 : 1;
                n++;
                var isLast = n >= count;
                // An F4 can tell of each, by EOCS.
                if(isLast || f4 && (R[2] & 0x400) != 0)
                {
                    R[0] |= 2;
                }
                Update();
                Chip.Dma.Ask("A1");
                if(!isLast)
                {
                    Next();
                }
                else if((R[2] & 2) != 0 && working == null)
                {
                    n = 0;
                    Next();
                }
            });
        }

        private void Update() => Chip.Interrupt(this, irq, (R[0] & 2) != 0 && (R[1] & 0x20) != 0);

        protected override uint Read(int at, int width)
        {
            if(at == 0x4C)
            {
                isNew = false;
                R[0] &= ~2u;
                Update();
            }
            if(at == 0x300)
            {
                return R[0] & 0x3f;
            }
            return base.Read(at, width);
        }

        protected override void Write(int at, uint value, int width)
        {
            if(at == 0)
            {
                R[0] &= value;
                Update();
                return;
            }
            var before = R[at / 4];
            base.Write(at, value, width);
            if(at == 4)
            {
                Update();
            }
            if(at != 8)
            {
                return;
            }
            // The calibration is done at once.
            var start = f4 ? 1u << 30 : 1u << 22;
            R[2] &= ~(start | (f4 ? 0 : 0xCu));
            if((value & 1) == 0)
            {
                Halt();
                return;
            }
            // An F1 that is on already begins when ADON is written again, and
            // nothing else changes.
            if((value & start) != 0 || !f4 && (before & 1) != 0 && value == before && (value & 0x100000) == 0)
            {
                Begin();
            }
        }

        public override void Reset()
        {
            base.Reset();
            isNew = false;
        }

        private int n;
        private bool isNew;
    }

    // Of the F0, G0 and L0: a set of channels in CHSELR.
    public class NewAdc : AdcBase
    {
        public NewAdc(Chip chip, ulong at, int enable, int bit) : base(chip, at, enable, bit, 12)
        {
            (g0, l0) = (chip.Family == "g0", chip.Family == "l0");
            chip.Dma.Wants["A1"] = () => (R[3] & 1) != 0 && isNew;
        }

        private readonly bool g0, l0;

        protected override ulong Hertz
        {
            get
            {
                var mode = R[4] >> 30;
                if(mode != 0)
                {
                    return Chip.Clock.Bus2 >> (mode == 3 ? 0 : (int)mode);
                }
                var by = g0 || l0 ? new ulong[] { 1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256, 1, 1, 1, 1 }[R[0x308 / 4] >> 18 & 15] : 1;
                return (g0 ? Chip.Clock.System : l0 ? Chip.Clock.Inner : 14000000) / by;
            }
        }

        protected override double? Own(int channel)
        {
            if(l0)
            {
                return channel == 18 ? 0.501 : channel == 17 ? 1.224 : (double?)null;
            }
            var temperature = g0 ? 12 : 16;
            return channel == temperature ? g0 ? 0.7475 : 1.4515 : channel == temperature + 1 ? g0 ? 1.212 : 1.23 : channel == temperature + 2 ? Chip.Volts / 3 : (double?)null;
        }

        // A G0 has its later channels elsewhere.
        protected override int? Pin(int channel) => !g0 ? base.Pin(channel) : channel < 8 ? channel : channel == 8 ? 16 : channel == 9 ? 17 : channel == 10 ? 18
            : channel == 11 ? 26 : channel >= 15 && channel < 17 ? 16 + channel - 4 : channel == 17 ? 36 : channel == 18 ? 37 : (int?)null;

        private double Cycles => (g0 || l0 ? new[] { 1.5, 3.5, 7.5, 12.5, 19.5, 39.5, 79.5, 160.5 } : new[] { 1.5, 7.5, 13.5, 28.5, 41.5, 55.5, 71.5, 239.5 })[R[5] & 7];

        private List<int> Channels()
        {
            var chosen = R[0xA];
            if(g0 && (R[3] & 1u << 21) != 0)
            {
                return Enumerable.Range(0, 8).Select(n => (int)(chosen >> 4 * n & 15)).TakeWhile(channel => channel != 15).ToList();
            }
            var all = Enumerable.Range(0, 19).Where(n => (chosen >> n & 1) != 0);
            return (R[3] & 4) != 0 ? all.Reverse().ToList() : all.ToList();
        }

        private void Next()
        {
            if(rest.Count == 0)
            {
                return;
            }
            var channel = rest[0];
            rest.RemoveAt(0);
            var bits = new[] { 12, 10, 8, 6 }[R[3] >> 3 & 3];
            Measure(channel, Cycles, bits + 0.5, bits, value =>
            {
                if(isNew)
                {
                    R[0] |= 0x10;
                }
                if(!isNew || (R[3] & 0x1000) != 0)
                {
                    R[0x10] = (R[3] & 0x20) != 0 ? value << 16 - bits : value;
                }
                isNew = true;
                R[0] |= 6;
                var isLast = rest.Count == 0;
                R[0] |= isLast ? 8u : 0;
                Update();
                Chip.Dma.Ask("A1");
                if(isLast && (R[3] & 0x2000) != 0)
                {
                    rest = Channels();
                }
                else if(isLast)
                {
                    R[2] &= ~4u;
                }
                Waits();
            });
        }

        // With WAIT the next is measured once this is read.
        private void Waits()
        {
            if(working == null && ((R[3] & 0x4000) == 0 || !isNew))
            {
                Next();
            }
        }

        private void Update() => Chip.Interrupt(this, irq, (R[0] & R[1] & 0x1f) != 0);

        protected override uint Read(int at, int width)
        {
            if(at == 0x40)
            {
                isNew = false;
                R[0] &= ~4u;
                Update();
                Waits();
            }
            return base.Read(at, width);
        }

        protected override void Write(int at, uint value, int width)
        {
            switch(at)
            {
            case 0:
                R[0] &= ~value;
                break;
            case 8:
                R[2] |= value & 0x10000005;
                if((value & 0x10) != 0)
                {
                    Halt();
                    rest.Clear();
                    R[2] &= ~4u;
                }
                if((value & 2) != 0)
                {
                    R[2] &= ~7u;
                }
                if((value & 1u << 31) != 0)
                {
                    // Calibrated at once.
                    R[0] |= 1u << 11;
                    R[0xB4 / 4] = 0x40;
                }
                if((value & 1) != 0)
                {
                    R[0] |= 1;
                }
                if((value & 4) != 0 && (R[2] & 1) != 0 && (R[3] >> 10 & 3) == 0)
                {
                    Halt();
                    rest = Channels();
                    Next();
                }
                break;
            default:
                base.Write(at, value, width);
                if(at == 0x28 && g0 || at == 0xC && g0)
                {
                    R[0] |= 1u << 13;
                }
                break;
            }
            Update();
        }

        public override void Reset()
        {
            base.Reset();
            rest.Clear();
            isNew = false;
        }

        private List<int> rest = new List<int>();
        private bool isNew;
    }

    // What the two converters of an L4, a G4 or an H7 share.
    public class AdcCommon : Part
    {
        public AdcCommon(Chip chip, ulong at, int enable, int bit) : base(chip, at, enable, bit, 0x10)
        {
        }

        public ulong Hertz
        {
            get
            {
                var mode = R[2] >> 16 & 3;
                if(mode != 0)
                {
                    return Chip.Clock.Wide >> (int)mode - 1 + (Chip.IsLarge ? 1 : 0);
                }
                var chosen = Chip.Clock.Choice(28);
                // The converters of an H7 go at half of what they get.
                var from = Chip.IsLarge ? Chip.Clock.Chosen('A', 0) / 2 : Chip.Family == "g4" && chosen == 1 ? Chip.Clock.Measures : Chip.Clock.System;
                return from / new ulong[] { 1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256, 1, 1, 1, 1 }[R[2] >> 18 & 15];
            }
        }
    }

    // Of the L4, G4 and H7: a list of channels in SQR, and a program that waits for
    // most of what it asks for.
    public class WideAdc : AdcBase
    {
        public WideAdc(Chip chip, int unit, ulong at, int enable, int bit, int irq, AdcCommon common) : base(chip, at, enable, bit, irq, 0x100)
        {
            (this.unit, this.common, g4, h7) = (unit, common, chip.Family == "g4", chip.IsLarge);
            chip.Dma.Wants[$"A{unit}"] = () => (R[3] & (h7 ? 3u : 1)) is 1 or 3 && isNew;
            Reset();
        }

        protected override ulong Hertz => Math.Max(1, common.Hertz);

        protected override double? Own(int channel)
        {
            if(h7)
            {
                return unit != 3 ? null : channel == 19 ? 1.216 : channel == 18 ? 0.61 : channel == 17 ? Chip.Volts / 4 : (double?)null;
            }
            if(unit != 1)
            {
                return null;
            }
            var (reference, temperature, battery) = g4 ? (18, 16, 17) : (0, 17, 18);
            return channel == reference ? 1.212 : channel == temperature ? 0.7475 : channel == battery ? Chip.Volts / 3 : (double?)null;
        }

        // By the channel, from 0: port and bit.
        private static readonly string[] L4 = " C0 C1 C2 C3 A0 A1 A2 A3 A4 A5 A6 A7 C4 C5 B0 B1".Split(' ');
        private static readonly string[] First = " A0 A1 A2 A3 B14 C0 C1 C2 C3 F0 B12 B1 - B11 B0".Split(' ');
        private static readonly string[] Second = " A0 A1 A6 A7 C4 C0 C1 C2 C3 F1 C5 B2 A5 B11 B15 - A4".Split(' ');

        private static readonly string[] LargeFirst = "- - F11 A6 C4 B1 F12 A7 C5 B0 C0 C1 C2 C3 A2 A3 A0 A1 A4 A5".Split(' ');
        private static readonly string[] LargeSecond = "- - F13 A6 C4 B1 F14 A7 C5 B0 C0 C1 C2 C3 A2 A3 - - A4 A5".Split(' ');
        private static readonly string[] LargeThird = "C2 C3 F9 F7 F5 F3 F10 F8 F6 F4 C0 C1 C2".Split(' ');

        protected override int? Pin(int channel)
        {
            var place = (h7 ? unit == 1 ? LargeFirst : unit == 2 ? LargeSecond : LargeThird : g4 ? unit == 1 ? First : Second : L4).ElementAtOrDefault(channel);
            return string.IsNullOrEmpty(place) || place == "-" ? (int?)null : 16 * (place[0] - 'A') + int.Parse(place.Substring(1));
        }

        private int Channel(int n) => (int)(R[12 + (n + 1) / 5] >> 6 * ((n + 1) % 5) & 31);

        private double Cycles(int channel) =>
            (h7 ? new[] { 1.5, 2.5, 8.5, 16.5, 32.5, 64.5, 387.5, 810.5 } : new[] { 2.5, 6.5, 12.5, 24.5, 47.5, 92.5, 247.5, 640.5 })[R[5 + channel / 10] >> 3 * (channel % 10) & 7];

        private void Next()
        {
            var channel = Channel(n);
            var bits = h7 ? new[] { 16, 14, 12, 10, 8, 14, 12, 8 }[R[3] >> 2 & 7] : new[] { 12, 10, 8, 6 }[R[3] >> 3 & 3];
            Measure(channel, Cycles(channel), h7 ? bits / 2 + 0.5 : bits + 0.5, bits, value =>
            {
                R[0] |= isNew ? 0x10u : 0;
                if(!isNew || (R[3] & 0x1000) != 0)
                {
                    R[0x10] = h7 ? value << (int)(R[4] >> 28) : (R[3] & (g4 ? 0x8000u : 0x20u)) != 0 ? value << 16 - bits : value;
                }
                isNew = true;
                var isLast = n++ >= (R[12] & 15);
                R[0] |= isLast ? 0xEu : 6;
                n = isLast ? 0 : n;
                goesOn = !isLast || (R[3] & 0x2000) != 0;
                R[2] &= goesOn ? ~0u : ~4u;
                Update();
                Chip.Dma.Ask($"A{unit}");
                Waits();
            });
        }

        // With AUTDLY the next is measured once this is read.
        private void Waits()
        {
            if(goesOn && working == null && ((R[3] & 0x4000) == 0 || !isNew))
            {
                goesOn = false;
                Next();
            }
        }

        private void Update() => Chip.Interrupt(this, irq, (R[0] & R[1] & 0x1f) != 0);

        protected override uint Read(int at, int width)
        {
            if(at == 0x40)
            {
                isNew = false;
                R[0] &= ~4u;
                Update();
                Waits();
            }
            return base.Read(at, width);
        }

        protected override void Write(int at, uint value, int width)
        {
            switch(at)
            {
            case 0:
                R[0] &= ~value;
                break;
            case 8:
                // What it does is set with a 1 and ends by itself; what stays is
                // its supply, and how it is calibrated.
                R[2] = R[2] & 5 | value & (h7 ? 0x7FFF0300u : 0x70000000);
                if((value & 0x10) != 0 || (value & 2) != 0)
                {
                    Halt();
                    goesOn = false;
                    R[2] &= (value & 2) != 0 ? ~5u : ~4u;
                    break;
                }
                if((value & 1) != 0)
                {
                    R[2] |= 1;
                    R[0] |= 1;
                }
                if((value & 4) != 0 && (R[2] & 1) != 0 && (R[3] >> 10 & 3) == 0)
                {
                    Halt();
                    R[2] |= 4;
                    n = 0;
                    Next();
                }
                break;
            default:
                base.Write(at, value, width);
                break;
            }
            Update();
        }

        public override void Reset()
        {
            base.Reset();
            R[2] = 0x20000000;
            R[3] = g4 || h7 ? 1u << 31 : 0;
            (n, isNew, goesOn) = (0, false, false);
        }

        private readonly int unit;
        private readonly AdcCommon common;
        private readonly bool g4, h7;
        private int n;
        private bool isNew, goesOn;
    }

    // A timer, with its channels.
    public class Timer : Part
    {
        public Timer(Chip chip, int unit, ulong at, int enable, int bit, bool isFast, int irq, int compares, int channels, bool is32) : base(chip, at, enable, bit)
        {
            (this.isFast, this.irq, this.compares, this.channels) = (isFast, irq, compares, channels);
            hasMain = unit == 1 || unit == 8 || unit >= 15 && unit <= 17;
            most = is32 ? 0xffffffff : 0xffff;
            Reset();
        }

        private ulong Hertz => isFast ? Chip.Clock.Timers2 : Chip.Clock.Timers1;
        private bool IsCounting => (R[0] & 1) != 0 && Slave < 1 | Slave > 3;
        private int Slave => (int)(R[2] & 7);
        private bool IsCentred => (R[0] & 0x60) != 0;
        private bool IsInput(int n) => (Mode(n) & 3) != 0;
        private uint Mode(int n) => R[6 + n / 2] >> 8 * (n % 2) & 0xff;
        // With the bit that is apart.
        private int Kind(int n) => (int)(Mode(n) >> 4 & 7 | R[6 + n / 2] >> 16 + 8 * (n % 2) << 3 & 8);

        private ulong Time(ulong ticks) => (ulong)(((UInt128)ticks * (divider + 1) * 1000000000000ul + Hertz - 1) / Hertz);

        // How far it has counted.
        private uint Count
        {
            get
            {
                if(!IsCounting)
                {
                    return count;
                }
                var ticks = (ulong)((UInt128)(Chip.Now - since) * Hertz / ((UInt128)(divider + 1) * 1000000000000ul));
                return (uint)(isDown ? count - Math.Min(ticks, count) : Math.Min(count + ticks, Math.Max(count, limit)));
            }
        }

        private void Hold()
        {
            var now = Count;
            // What is left of a tick stays.
            if(IsCounting && now != count)
            {
                since += Time(isDown ? count - now : now - count);
            }
            else if(!IsCounting)
            {
                since = Chip.Now;
            }
            count = now;
        }

        // Waits for what comes next: a compare, or the end.
        private void Plan()
        {
            Chip.Cancel(ref next);
            if(!IsCounting || !IsOn || limit == 0)
            {
                return;
            }
            // As many ticks as it takes to get there.
            var ticks = isDown ? count == 0 ? 1ul : IsCentred ? count : count + 1ul : IsCentred ? Math.Max(1ul, limit - Math.Min(count, limit)) : limit - (ulong)Math.Min(count, limit) + 1;
            for(var n = 0; n < channels; n++)
            {
                if(!IsInput(n) && (Kind(n) != 0 || (R[3] >> n + 1 & 1) != 0))
                {
                    var at = compare[n];
                    if(isDown ? at < count : at > count && at <= limit)
                    {
                        ticks = Math.Min(ticks, isDown ? count - at : at - count);
                    }
                }
            }
            next = Chip.At(since + Time(ticks), () =>
            {
                next = null;
                Step(ticks);
            });
        }

        private void Step(ulong ticks)
        {
            since += Time(ticks);
            var ends = isDown ? IsCentred ? ticks >= count : ticks > count : IsCentred ? count + ticks >= limit : count + ticks > limit;
            count = isDown ? (uint)(count - Math.Min(ticks, count)) : (uint)Math.Min(count + ticks, limit);
            if(ends)
            {
                if(IsCentred)
                {
                    isDown = !isDown;
                    count = isDown ? limit : 0;
                }
                else
                {
                    count = isDown ? limit : 0;
                }
                if(repeats > 0)
                {
                    repeats--;
                }
                else
                {
                    Renew(false);
                }
                if(!IsCentred)
                {
                    count = isDown ? limit : 0;
                }
            }
            for(var n = 0; n < channels; n++)
            {
                if(!IsInput(n) && compare[n] == count)
                {
                    R[4] |= 2u << n;
                    level[n] = Kind(n) == 1 ? true : Kind(n) == 2 ? false : Kind(n) == 3 ? !level[n] : level[n];
                }
            }
            Interrupts();
            Plan();
        }

        // The update: what was written takes effect.
        private void Renew(bool byHand)
        {
            if((R[0] & 2) != 0)
            {
                return;
            }
            (divider, limit, repeats) = (R[10], R[11], R[12] & 0xff);
            for(var n = 0; n < channels; n++)
            {
                compare[n] = IsInput(n) ? compare[n] : R[13 + n];
            }
            if(!byHand || (R[0] & 4) == 0)
            {
                R[4] |= 1;
            }
            if(!byHand && (R[0] & 8) != 0)
            {
                R[0] &= ~1u;
            }
        }

        private void Interrupts()
        {
            var active = R[3] & R[4];
            Chip.Interrupt((this, 0), irq, (active & (irq == compares ? 0x1fu : 1u)) != 0);
            if(irq != compares)
            {
                Chip.Interrupt((this, 1), compares, (active & 0x1e) != 0);
            }
        }

        // The level at the pin of a channel, or nothing where it is off.
        public bool? Output(int n, bool isOther)
        {
            var enable = R[8] >> 4 * n;
            if(!IsOn || n >= channels || IsInput(n) || (enable & (isOther ? 4 : 1)) == 0 || hasMain && (R[17] & 0x8000) == 0)
            {
                return null;
            }
            var now = Count;
            var kind = Kind(n);
            var active = kind == 4 ? false : kind == 5 ? true : kind == 6 || kind == 7 ? (isDown ? now <= compare[n] : now < compare[n]) == (kind == 6) : level[n];
            var isTurned = (enable & (isOther ? 8 : 2)) != 0;
            // The other one of a pair is its opposite, if both are on.
            return active ^ isTurned ^ (isOther && (enable & 1) != 0);
        }

        // A pin of a channel has changed.
        public void Edge(int n, bool rises)
        {
            if(!IsOn || n >= channels)
            {
                return;
            }
            var state = inputs[n];
            inputs[n] = rises;
            if(state == rises)
            {
                return;
            }
            if(Slave >= 1 && Slave <= 3 && n < 2 && (R[0] & 1) != 0)
            {
                // An encoder: each edge of one counts by the level of the other.
                var (one, other) = (rises ^ (R[8] >> 4 * n & 2) != 0, inputs[1 - n] ^ (R[8] >> 4 * (1 - n) & 2) != 0);
                if(n == 0 && Slave != 1 || n == 1 && Slave != 2)
                {
                    var up = one != other == (n == 0);
                    count = up ? count >= limit ? 0 : count + 1 : count == 0 ? limit : count - 1;
                    R[0] = up ? R[0] & ~0x10u : R[0] | 0x10;
                }
            }
            // Each channel listens to its own pin or to that of its neighbour.
            foreach(var at in new[] { n, n ^ 1 })
            {
                if(at >= channels || (Mode(at) & 3) != (at == n ? 1 : 2) || (R[8] >> 4 * at & 1) == 0)
                {
                    continue;
                }
                var edge = R[8] >> 4 * at & 0xA;
                if(edge == 0xA || rises == (edge == 0))
                {
                    R[4] |= (R[4] >> at + 1 & 1) != 0 ? 0x200u << at : 0;
                    R[13 + at] = compare[at] = Count;
                    R[4] |= 2u << at;
                }
                // The counter begins again with the edge that it goes by.
                var trigger = R[2] >> 4 & 7;
                if(Slave == 4 && (trigger == 5 && n == 0 || trigger == 6 && n == 1) && rises == ((R[8] >> 4 * n & 2) == 0) && at == n)
                {
                    (count, since) = (0, Chip.Now);
                    Plan();
                }
            }
            Interrupts();
        }

        protected override uint Kept(int at) => at == 0x10 ? 0xffffffff : base.Kept(at);

        protected override uint Read(int at, int width)
        {
            if(at == 0x24)
            {
                return Count;
            }
            if(at == 0)
            {
                return R[0] & ~0x10u | (Slave >= 1 && Slave <= 3 ? R[0] & 0x10 : isDown ? 0x10u : 0);
            }
            if(at >= 0x34 && at <= 0x40 && (at - 0x34) / 4 < channels && IsInput((at - 0x34) / 4))
            {
                R[4] &= ~(2u << (at - 0x34) / 4);
                Interrupts();
            }
            return base.Read(at, width);
        }

        protected override void Write(int at, uint value, int width)
        {
            Hold();
            switch(at)
            {
            case 0:
                R[0] = value;
                isDown = IsCentred ? isDown : (value & 0x10) != 0;
                since = (value & 1) != 0 && next == null ? Chip.Now : since;
                break;
            case 0x10:
                R[4] &= value;
                break;
            case 0x14:
                if((value & 1) != 0)
                {
                    Renew(true);
                    (count, since) = (isDown && !IsCentred ? limit : 0, Chip.Now);
                    isDown &= !IsCentred;
                }
                R[4] |= value & 0x1e;
                break;
            case 0x24:
                (count, since) = (value & most, Chip.Now);
                break;
            case 0x28:
                R[10] = value & 0xffff;
                break;
            case 0x2C:
                R[11] = value & most;
                // Without ARPE it takes effect at once.
                limit = (R[0] & 0x80) == 0 ? R[11] : limit;
                break;
            case 0x44:
                R[17] = value;
                break;
            default:
                base.Write(at, value, width);
                break;
            }
            for(var n = 0; n < channels; n++)
            {
                if(!IsInput(n) && (Mode(n) & 8) == 0)
                {
                    compare[n] = R[13 + n] & most;
                }
                level[n] = Kind(n) == 4 ? false : Kind(n) == 5 ? true : level[n];
            }
            Interrupts();
            Plan();
        }

        public override void Reclock()
        {
            // From here on it counts at the new speed: what it has counted so far
            // was kept each time that something changed, and the rest is small.
            if(IsCounting)
            {
                since = Chip.Now;
                Plan();
            }
        }

        public override void Reset()
        {
            base.Reset();
            R[11] = limit = most;
            (divider, count, since, repeats, isDown) = (0, 0, Chip.Now, 0, false);
            Array.Clear(compare, 0, 4);
            Array.Clear(level, 0, 4);
            Chip.Cancel(ref next);
            Chip.Interrupt((this, 0), irq, false);
            Chip.Interrupt((this, 1), compares, false);
        }

        private readonly bool isFast, hasMain;
        private readonly int irq, compares, channels;
        private readonly uint most;
        private readonly uint[] compare = new uint[4];
        private readonly bool[] level = new bool[4], inputs = new bool[4];
        private uint count, limit, divider, repeats;
        private ulong since;
        private bool isDown;
        private Alarm next;
    }

    // The DMA: a part asks for it by its name, and the program has said which
    // channel serves that.
    public class Dmas
    {
        public Dmas(Chip chip)
        {
            this.chip = chip;
            var f4 = chip.Family == "f4";
            var enable = f4 || chip.Family == "l0" ? 0x30 : chip.Family == "g0" ? 0x38 : chip.IsWide ? 0x48 : chip.IsLarge ? 0xD8 : 0x14;
            units.Add(new Unit(this, 1, f4 ? 0x40026000ul : 0x40020000ul, enable, f4 ? 21 : 0));
            if(chip.Family == "f1" || f4 || chip.IsWide || chip.IsLarge)
            {
                units.Add(new Unit(this, 2, f4 ? 0x40026400ul : 0x40020400ul, enable, f4 ? 22 : 1));
            }
            if(chip.Family == "g0" || chip.Family == "g4" || chip.IsLarge)
            {
                mux = new Mux(chip, chip.IsLarge ? -1 : enable, chip.Family == "g0" ? 0 : 2);
            }
            // The large F0 have a register with which part each channel serves, the
            // others a bit in SYSCFG for each part that can go elsewhere.
            var isLarge = chip.Family == "f0" && chip.Flash.Size > 0x20000;
            hasChoice = isLarge || chip.Family == "l0" || chip.Family == "l4";
            if(isLarge)
            {
                units.Add(new Unit(this, 2, 0x40020400, enable, 1));
            }
            // By unit, channel, and the request within that, or the bit, which
            // is less than nothing when it has to be off.
            var served = f4 ? "A1 2.0.0 2.4.0 U1T 2.7.4 U1R 2.2.4 2.5.4 U6T 2.6.5 2.7.5 U6R 2.1.5 2.2.5 U2T 1.6.4 U2R 1.5.4 U3T 1.3.4 1.4.7 U3R 1.1.4 U4T 1.4.4 U4R 1.2.4 "
                    + "U5T 1.7.4 U5R 1.0.4 S1R 2.0.3 2.2.3 S1T 2.3.3 2.5.3 S2R 1.3.0 S2T 1.4.0 S3R 1.0.0 1.2.0 S3T 1.5.0 1.7.0 I1R 1.0.1 1.5.1 I1T 1.6.1 1.7.1 I2R 1.2.7 1.3.7 I2T 1.7.7 "
                    + "I3R 1.2.3 I3T 1.4.3"
                : chip.Family == "f1" ? "A1 1.1 U1T 1.4 U1R 1.5 U2T 1.7 U2R 1.6 U3T 1.2 U3R 1.3 U4R 2.3 U4T 2.5 S1R 1.2 S1T 1.3 S2R 1.4 S2T 1.5 S3R 2.1 S3T 2.2 I1T 1.6 I1R 1.7 I2T 1.4 I2R 1.5"
                : chip.Family == "l0" ? "A1 1.1.0 1.2.0 I1T 1.2.6 1.6.6 I1R 1.3.6 1.7.6 I2T 1.4.7 I2R 1.5.7 I3T 1.2.14 1.4.14 I3R 1.3.14 1.5.14 U9T 1.2.5 1.7.5 U9R 1.3.5 1.6.5 S1R 1.2.1 S1T 1.3.1 "
                    + "S2R 1.4.2 1.6.2 S2T 1.5.2 1.7.2 U1T 1.2.3 1.4.3 U1R 1.3.3 1.5.3 U2T 1.4.4 1.7.4 U2R 1.5.4 1.6.4 U4R 1.2.12 1.6.12 U4T 1.3.12 1.7.12 U5R 1.2.13 1.6.13 U5T 1.3.13 1.7.13"
                : chip.Family == "l4" ? "A1 1.1.0 2.3.0 A2 1.2.0 2.4.0 I1T 1.6.3 2.7.5 I1R 1.7.3 2.6.5 I2T 1.4.3 I2R 1.5.3 I3T 1.2.3 I3R 1.3.3 U9T 2.6.4 U9R 2.7.4 S1R 1.2.1 2.3.4 S1T 1.3.1 2.4.4 S2R 1.4.1 S2T 1.5.1 "
                    + "S3R 2.1.3 S3T 2.2.3 U1T 1.4.2 2.6.2 U1R 1.5.2 2.7.2 U2R 1.6.2 U2T 1.7.2 U3T 1.2.2 U3R 1.3.2 U4T 2.3.2 U4R 2.5.2 U5T 2.1.2 U5R 2.2.2"
                : chip.IsLarge ? "A1 9 A2 10 I1R 33 I1T 34 I2R 35 I2T 36 S1R 37 S1T 38 S2R 39 S2T 40 U1R 41 U1T 42 U2R 43 U2T 44 U3R 45 U3T 46 S3R 61 S3T 62 U4R 63 U4T 64 U5R 65 U5T 66 U6R 71 U6T 72 I3R 73 I3T 74 "
                    + "U7R 79 U7T 80 U8R 81 U8T 82"
                : chip.Family == "g4" ? "A1 5 S1R 10 S1T 11 S2R 12 S2T 13 S3R 14 S3T 15 I1R 16 I1T 17 I2R 18 I2T 19 I3R 20 I3T 21 U1R 24 U1T 25 U2R 26 U2T 27 U3R 28 U3T 29 U4R 30 U4T 31 U5R 32 U5T 33 U9R 34 U9T 35 A2 36"
                : hasChoice ? "A1 1.1.1 1.2.1 2.5.1 U1R 1.1.8 1.3.8 1.5.8 1.6.8 2.2.8 2.3.8 U2R 1.1.9 1.3.9 1.5.9 1.6.9 2.2.9 2.3.9 U3R 1.1.10 1.3.10 1.5.10 1.6.10 2.2.10 2.3.10 U4R 1.1.11 1.3.11 1.5.11 1.6.11 2.2.11 2.3.11 U5R 1.1.12 1.3.12 1.5.12 1.6.12 2.2.12 2.3.12 U6R 1.1.13 1.3.13 1.5.13 1.6.13 2.2.13 2.3.13 U7R 1.1.14 1.3.14 1.5.14 1.6.14 2.2.14 2.3.14 U8R 1.1.15 1.3.15 1.5.15 1.6.15 2.2.15 2.3.15 I1T 1.2.2 1.6.2 S1R 1.2.3 2.3.3 U1T 1.2.8 1.4.8 1.7.8 2.1.8 2.4.8 2.5.8 U2T 1.2.9 1.4.9 1.7.9 2.1.9 2.4.9 2.5.9 U3T 1.2.10 1.4.10 1.7.10 2.1.10 2.4.10 2.5.10 U4T 1.2.11 1.4.11 1.7.11 2.1.11 2.4.11 2.5.11 U5T 1.2.12 1.4.12 1.7.12 2.1.12 2.4.12 2.5.12 U6T 1.2.13 1.4.13 1.7.13 2.1.13 2.4.13 2.5.13 U7T 1.2.14 1.4.14 1.7.14 2.1.14 2.4.14 2.5.14 U8T 1.2.15 1.4.15 1.7.15 2.1.15 2.4.15 2.5.15 I1R 1.3.2 1.7.2 S1T 1.3.3 2.4.3 I2T 1.4.2 2.1.2 S2R 1.4.3 1.6.3 I2R 1.5.2 2.2.2 S2T 1.5.3 1.7.3"
                : chip.Family == "f0" ? "A1 1.1.-8 1.2.8 U1T 1.2.-9 1.4.9 U1R 1.3.-10 1.5.10 S2R 1.4.-24 1.6.24 S2T 1.5.-24 1.7.24 U2T 1.4.-25 1.7.25 U2R 1.5.-25 1.6.25 I1T 1.2.-27 1.6.27 I1R 1.3.-27 1.7.27 S1R 1.2 S1T 1.3 I2T 1.4 I2R 1.5 U3T 1.7.-26 1.2.26 U3R 1.6.-26 1.3.26"
                : "A1 5 I1R 10 I1T 11 I2R 12 I2T 13 S1R 16 S1T 17 S2R 18 S2T 19 U1R 50 U1T 51 U2R 52 U2T 53 U3R 54 U3T 55 U4R 56 U4T 57";
            List<int[]> places = null;
            foreach(var word in served.Split(' ', StringSplitOptions.RemoveEmptyEntries))
            {
                if(char.IsLetter(word[0]))
                {
                    by[word] = places = new List<int[]>();
                }
                else
                {
                    places.Add(word.Split('.').Select(int.Parse).ToArray());
                }
            }
        }

        // Whether a channel serves the part as the program has chosen.
        private bool Is(Unit unit, int[] place)
        {
            if(place.Length < 3)
            {
                return true;
            }
            var n = place[1] - unit.First;
            if(chip.Family == "f0" && !hasChoice)
            {
                return (chip.Exti.Choice0 >> Math.Abs(place[2]) & 1) != 0 == place[2] > 0;
            }
            return place[2] == (hasChoice ? unit.R[0x2A] >> 4 * n & 15 : unit.Request(n));
        }

        private readonly bool hasChoice;

        // Whether a part has or needs something now.
        public readonly Dictionary<string, Func<bool>> Wants = new Dictionary<string, Func<bool>>();

        public void Ask(string key)
        {
            if(!by.TryGetValue(key, out var places) || !Wants.TryGetValue(key, out var wants) || !wants() || !asking.Add(key))
            {
                return;
            }
            foreach(var unit in units)
            {
                for(var n = 0; n < unit.Count; n++)
                {
                    var serves = mux != null ? (mux.R[n + 8 * (unit.Number - 1)] & 0x7f) == places[0][0]
                        : places.Any(place => place[0] == unit.Number && place[1] == n + unit.First && Is(unit, place));
                    while(serves && wants() && unit.Serve(n))
                    {
                    }
                }
            }
            asking.Remove(key);
        }

        // How many the channel that serves a part is still to move.
        public uint Left(string key)
        {
            foreach(var place in by.GetValueOrDefault(key) ?? new List<int[]>())
            {
                var unit = units.FirstOrDefault(unit => place.Length > 1 && unit.Number == place[0]);
                var left = unit?.Left(place[1] - unit.First) ?? 0;
                if(left > 0 && Is(unit, place))
                {
                    return left;
                }
            }
            return 0;
        }

        private void AskAll()
        {
            foreach(var key in by.Keys)
            {
                Ask(key);
            }
        }

        private class Mux : Part
        {
            public Mux(Chip chip, int enable, int bit) : base(chip, 0x40020800, enable, bit)
            {
            }
        }

        private class Unit : Part
        {
            public Unit(Dmas all, int number, ulong at, int enable, int bit) : base(all.chip, at, enable, bit)
            {
                this.all = all;
                Number = number;
                isNew = all.chip.Family == "f4" || all.chip.IsLarge;
                // The smallest G4 has six.
                Count = isNew ? 8 : all.chip.Family == "g4" ? all.chip.Memory > 0x8000 ? 8 : 6 : number == 2 && all.chip.Family != "l4" ? 5 : 7;
                First = isNew ? 0 : 1;
                state = new (uint left, uint full, uint from, uint to)[Count];
            }

            public readonly int Number, Count, First;

            private int Place(int n) => (isNew ? 0x10 + 0x18 * n : 8 + 20 * n) / 4;

            public uint Request(int n) => R[Place(n)] >> 25 & 7;

            private bool IsGoing(int n) => (R[Place(n)] & 1) != 0 && state[n].left > 0;

            public uint Left(int n) => IsGoing(n) ? state[n].left : 0;

            // Moves one. Says whether it did.
            public bool Serve(int n)
            {
                if(!IsOn || !IsGoing(n))
                {
                    return false;
                }
                var control = R[Place(n)];
                // The same things are at other places.
                var (toPart, turns, partGoes, memoryGoes, partWide, memoryWide) = isNew
                    ? ((control >> 6 & 3) == 1, (control & 0x100) != 0, (control & 0x200) != 0, (control & 0x400) != 0, 1u << (int)(control >> 11 & 3), 1u << (int)(control >> 13 & 3))
                    : ((control & 0x10) != 0, (control & 0x20) != 0, (control & 0x40) != 0, (control & 0x80) != 0, 1u << (int)(control >> 8 & 3), 1u << (int)(control >> 10 & 3));
                // Without its FIFO an F4 takes the width of the part for both.
                memoryWide = isNew && (R[Place(n) + 5] & 4) == 0 ? partWide : memoryWide;
                ref var now = ref state[n];
                var (part, memory) = (now.from, now.to);
                if(Chip.IsLarge && (memory < 0x10000 || memory >= 0x20000000 && memory < 0x20020000))
                {
                    Chip.Stop($"DMA{Number} is to use the memory at 0x{memory:x8}, which only the processor reaches: what DMA reads or writes belongs at 0x24000000 or in another of the chip's memories");
                    R[Place(n)] &= ~1u;
                    return false;
                }
                now.from += partGoes ? partWide : 0;
                now.to += memoryGoes ? memoryWide : 0;
                now.left--;
                R[Place(n) + 1] = now.left;
                if(toPart)
                {
                    Put(part, partWide, Get(memory, memoryWide));
                }
                else
                {
                    Put(memory, memoryWide, Get(part, partWide));
                }
                if(now.left == now.full / 2)
                {
                    Flag(n, isNew ? 0x10u : 4u);
                }
                if(now.left == 0)
                {
                    Flag(n, isNew ? 0x20u : 2u);
                    if(turns)
                    {
                        Begin(n);
                    }
                    else if(isNew)
                    {
                        R[Place(n)] &= ~1u;
                    }
                }
                Update(n);
                return true;
            }

            private uint Get(uint at, uint wide) => wide == 1 ? Chip.Bus.ReadByte(at) : wide == 2 ? Chip.Bus.ReadWord(at) : Chip.Bus.ReadDoubleWord(at);

            private void Put(uint at, uint wide, uint value)
            {
                switch(wide)
                {
                case 1:
                    Chip.Bus.WriteByte(at, (byte)value);
                    break;
                case 2:
                    Chip.Bus.WriteWord(at, (ushort)value);
                    break;
                default:
                    Chip.Bus.WriteDoubleWord(at, value);
                    break;
                }
            }

            private (int register, int shift) Flags(int n) => isNew ? (n / 4, new[] { 0, 6, 16, 22 }[n % 4]) : (0, 4 * n);

            private void Flag(int n, uint bits)
            {
                var (register, shift) = Flags(n);
                R[register] |= (isNew ? bits : bits | 1) << shift;
            }

            private void Update(int n)
            {
                var (register, shift) = Flags(n);
                var (flags, control) = (R[register] >> shift, R[Place(n)]);
                var active = isNew ? (flags & 0x20) != 0 && (control & 0x10) != 0 || (flags & 0x10) != 0 && (control & 8) != 0 : (flags & control & 0xE) != 0;
                var irq = isNew ? Number == 1 ? n < 7 ? 11 + n : 47 : n < 5 ? 56 + n : 63 + n : Chip.Family == "f1" ? Number == 1 ? 11 + n : Math.Min(56 + n, 59)
                    : Chip.IsWide ? Number == 1 ? n < 7 ? 11 + n : 96 : n < 5 ? 56 + n : (Chip.Family == "l4" ? 63 : 92) + n
                    : Number == 2 ? n < 2 ? 10 : 11 : n == 0 ? 9 : n < 3 ? 10 : 11;
                Chip.Interrupt((this, n), irq, active);
            }

            private void Begin(int n)
            {
                var place = Place(n);
                var count = state[n].full != 0 && state[n].left == 0 && (R[place] & 1) != 0 ? state[n].full : R[place + 1] & 0xffff;
                state[n] = (count, count, R[place + 2], R[place + 3]);
                R[place + 1] = count;
            }

            protected override void Write(int at, uint value, int width)
            {
                var clears = isNew ? at == 8 || at == 0xC : at == 4;
                if(clears)
                {
                    R[isNew ? (at - 8) / 4 : 0] &= ~value;
                }
                else if(at >= (isNew ? 0x10 : 8))
                {
                    var n = (at / 4 - Place(0)) / (isNew ? 6 : 5);
                    if(n >= Count)
                    {
                        // CSELR
                        R[at / 4] = value;
                        return;
                    }
                    var before = R[at / 4];
                    R[at / 4] = value;
                    if(at / 4 == Place(n) && (value & ~before & 1) != 0)
                    {
                        state[n].full = 0;
                        Begin(n);
                        // From memory to memory it asks nobody.
                        while((isNew ? (value >> 6 & 3) == 2 : (value & 0x4000) != 0) && Serve(n))
                        {
                        }
                        all.AskAll();
                    }
                }
                for(var n = 0; n < Count; n++)
                {
                    Update(n);
                }
            }

            public override void Reset()
            {
                base.Reset();
                Array.Clear(state, 0, state.Length);
                for(var n = 0; n < Count; n++)
                {
                    Update(n);
                }
            }

            private readonly Dmas all;
            private readonly bool isNew;
            private readonly (uint left, uint full, uint from, uint to)[] state;
        }

        private readonly Chip chip;
        private readonly Mux mux;
        private readonly List<Unit> units = new List<Unit>();
        private readonly Dictionary<string, List<int[]>> by = new Dictionary<string, List<int[]>>();
        private readonly HashSet<string> asking = new HashSet<string>();
    }

    // The flash as a program writes to it itself. All is done at once.
    public class FlashControl : Part
    {
        public FlashControl(Chip chip, ulong at) : base(chip, at)
        {
            Reset();
        }

        public override void Reset()
        {
            base.Reset();
            if(Chip.IsLarge)
            {
                R[3] = 0x31;
                R[6] = 1;
                R[0x43] = 0x31;
                R[7] = R[8] = 0x0FFFAAF0;
                return;
            }
            R[Control] = IsLow ? 7 : 1u << 31 >> (IsOld ? 24 : 0);
            if(Chip.IsWide)
            {
                R[8] = 0xFFEFF8AA;
            }
            before = null;
        }

        private bool IsOld => Chip.Family == "f1" || Chip.Family == "f0";
        private bool IsNew => Chip.Family == "g0" || Chip.IsWide;
        // An L0 clears a page when its first word is written, after ERASE.
        private bool IsLow => Chip.Family == "l0";
        private int Control => IsLow ? 1 : IsNew ? 5 : 4;

        protected override uint Read(int at, int width) => base.Read(at, width) | (IsLow && at == 0x18 ? 8u : 0);

        protected override void Write(int at, uint value, int width)
        {
            if(IsLow)
            {
                WriteLow(at, value);
                return;
            }
            if(Chip.IsLarge)
            {
                WriteLarge(at, value);
                return;
            }
            if(at == (IsNew ? 8 : 4))
            {
                // The second key opens it.
                R[Control] &= value == 0xCDEF89AB ? IsOld ? ~0x80u : ~(1u << 31) : 0xffffffff;
                return;
            }
            if(at == (IsNew ? 0x10 : 0xC))
            {
                R[at / 4] &= ~value;
                return;
            }
            base.Write(at, value, width);
            if(at != 4 * Control || (value & (IsOld ? 0x40u : 0x10000u)) == 0)
            {
                return;
            }
            R[Control] &= ~(IsOld ? 0x40u : 0x10000u);
            long from = 0, size = 0;
            if((value & 2) != 0)
            {
                if(IsOld)
                {
                    size = Chip.Flash.Size > 0x20000 ? 0x800 : 0x400;
                    from = (R[5] - 0x08000000) / size * size;
                }
                else if(IsNew)
                {
                    (from, size) = ((value >> 3 & (Chip.Family == "l4" ? 0xff : 0x7f)) * 0x800, 0x800);
                    from += Chip.IsWide && (value & 0x800) != 0 ? Chip.Flash.Size / 2 : 0;
                }
                else
                {
                    var n = value >> 3 & 15;
                    (from, size) = n < 4 ? (n * 0x4000, 0x4000) : n == 4 ? (0x10000, 0x10000) : ((n - 4) * 0x20000, 0x20000);
                }
            }
            Clear(from, size, 0xff);
        }

        private void Clear(long from, long size, byte to)
        {
            if(size > 0 && from >= 0 && from + size <= Chip.Flash.Size)
            {
                Chip.Flash.WriteBytes(from, Enumerable.Repeat(to, (int)size).ToArray(), 0, (int)size);
            }
        }

        private void WriteLow(int at, uint value)
        {
            switch(at)
            {
            case 0xC:
                R[1] &= value == 0x02030405 ? ~1u : ~0u;
                break;
            case 0x10:
                R[1] &= value == 0x13141516 ? ~2u : ~0u;
                break;
            case 0x14:
                R[1] &= value == 0x24252627 ? ~4u : ~0u;
                break;
            case 0x18:
                R[6] &= ~value;
                break;
            case 4:
                R[1] = value;
                uint[] Firsts() => Enumerable.Range(0, (int)(Chip.Flash.Size / Page)).Select(n => Chip.Flash.ReadDoubleWord(Page * n)).ToArray();
                if((value & 0x208) == 0x208)
                {
                    before ??= Firsts();
                }
                else if(before != null)
                {
                    // The memory does not tell of what is written to it.
                    var now = Firsts();
                    for(var n = 0; n < now.Length; n++)
                    {
                        Clear(Page * n, now[n] != before[n] ? Page : 0, 0);
                    }
                    before = null;
                }
                break;
            default:
                base.Write(at, value, 4);
                break;
            }
        }

        // Each of its two banks has the same registers.
        private void WriteLarge(int at, uint value)
        {
            var bank = at >= 0x100 ? 0x100 : 0;
            switch(at - bank)
            {
            case 4:
                R[(0xC + bank) / 4] &= value == 0xCDEF89AB ? ~1u : ~0u;
                break;
            case 8:
                R[6] &= value == 0x4C5D6E7F ? ~1u : ~0u;
                break;
            case 0x10:
                break;
            case 0x14:
                R[(0x10 + bank) / 4] &= ~value;
                break;
            case 0xC:
                R[at / 4] = value & ~0x80u;
                if((value & 0x85) == 0x84)
                {
                    Clear((bank != 0 ? 0x100000 : 0) + (value >> 8 & 7) * 0x20000, 0x20000, 0xff);
                }
                break;
            default:
                R[at / 4] = value;
                break;
            }
        }

        private const long Page = 0x80;
        private uint[] before;
    }

    // What a program waits for when it sets up its supply.
    public class Power : Part
    {
        public Power(Chip chip, ulong at) : base(chip, at)
        {
            Reset();
        }

        public override void Reset()
        {
            base.Reset();
            // The range of its supply.
            R[0] = Chip.IsWide ? 0x200u : Chip.Family == "l0" ? 0x1000u : 0;
            R[0x20] = Chip.Family == "g4" ? 0x100u : 0;
            if(Chip.IsLarge)
            {
                R[3] = 6;
                R[6] = 0x4000;
            }
        }

        protected override uint Read(int at, int width) => base.Read(at, width)
            | (Chip.IsLarge ? at == 4 ? 0x2000u | R[6] & 0xC000 : at == 0x18 ? 0x2000u : 0 : at != 4 ? 0 : Chip.Family == "f4" ? 0x4000u | (R[0] & 0x30000) : Chip.Family == "l0" ? 8u : 0);
    }

    // The watchdog with a clock of its own (IWDG).
    public class Watchdog : Part
    {
        public Watchdog(Chip chip, ulong at) : base(chip, at)
        {
            Reset();
        }

        public override void Reset()
        {
            base.Reset();
            R[2] = 0xfff;
            Chip.Cancel(ref bite);
        }

        protected override void Write(int at, uint value, int width)
        {
            if(at != 0)
            {
                base.Write(at, value, width);
                return;
            }
            if(value == 0xCCCC || value == 0xAAAA && bite != null)
            {
                Chip.Cancel(ref bite);
                var hertz = Chip.Family == "f1" || Chip.Family == "f0" ? 40000ul : Chip.Family == "l0" ? 37000ul : 32000ul;
                var ticks = ((R[2] & 0xfff) + 1ul) * (4ul << (int)Math.Min(6, R[1] & 7));
                bite = Chip.After(ticks * (1000000000000ul / hertz), () =>
                {
                    bite = null;
                    Chip.Machine.RequestReset();
                });
            }
        }

        protected override uint Read(int at, int width) => at == 0xC ? 0 : base.Read(at, width);

        private Alarm bite;
    }

    // The checksum (CRC), with its usual polynomial.
    public class Checksum : Part
    {
        public Checksum(Chip chip, ulong at) : base(chip, at)
        {
            Reset();
        }

        public override void Reset()
        {
            base.Reset();
            R[0] = 0xffffffff;
            R[4] = 0xffffffff;
            R[5] = 0x04C11DB7;
        }

        protected override bool IsNarrow(int at) => at == 0;

        protected override void Write(int at, uint value, int width)
        {
            if(at == 8 && (value & 1) != 0)
            {
                R[0] = R[4];
                R[2] = value & ~1u;
            }
            else if(at != 0)
            {
                base.Write(at, value, width);
            }
            else
            {
                R[0] ^= value << 32 - 8 * width;
                for(var n = 0; n < 8 * width; n++)
                {
                    R[0] = (R[0] & 1u << 31) != 0 ? R[0] << 1 ^ 0x04C11DB7 : R[0] << 1;
                }
            }
        }
    }
}
