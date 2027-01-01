library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;

entity counter is
    generic (N : natural := 4);
    port (clk : in std_logic; q : out unsigned(N - 1 downto 0));
end entity;

architecture rtl of counter is
    signal n_i : unsigned(N - 1 downto 0) := (others => '0');
begin
    process (clk) begin
        if rising_edge(clk) then
            n_i <= n_i + 1;
        end if;
    end process;
    q <= n_i;
end architecture;

library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;

entity Board is
    port (Clk : in std_logic; KEY : in std_logic; LED : out std_logic; d : out std_logic_vector(3 downto 0));
end entity;

architecture rtl of Board is
    signal q : unsigned(3 downto 0);
begin
    c : entity work.counter generic map (N => 4) port map (clk => Clk, q => q);
    LED <= not KEY;
    d <= std_logic_vector(q);
end architecture;
