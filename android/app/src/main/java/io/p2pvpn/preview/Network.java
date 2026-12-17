package io.p2pvpn.preview;

import java.util.regex.Pattern;

/** Mirrors the desktop IPv4 and host limits without performing DNS lookups. */
final class Network {
    static final String DEFAULT_SUBNET = "10.100.0.0/16";
    private static final Pattern HOST = Pattern.compile("[A-Za-z0-9._-]{1,64}");
    private static final Pattern ADDRESS = Pattern.compile("(?:[0-9]{1,3}\\.){3}[0-9]{1,3}");
    private final int base, mask, prefix;

    private Network(int address, int prefix) {
        if (prefix < 8 || prefix > 30) throw new IllegalArgumentException();
        this.prefix = prefix;
        mask = -1 << (32 - prefix);
        base = address & mask;
    }

    static boolean validName(String name) {
        if (name.isEmpty() || name.length() > 64 || name.regionMatches(true, 0, "dpvn:", 0, 5)
                || name.regionMatches(true, 0, "p2pvpn1:", 0, 8)) return false;
        boolean visible = false;
        for (int i = 0; i < name.length();) {
            int c = name.codePointAt(i);
            if (Character.isISOControl(c) || Character.getType(c) == Character.FORMAT) return false;
            if (!Character.isSpaceChar(c)) visible = true;
            i += Character.charCount(c);
        }
        return visible;
    }

    static boolean validHost(String value) {
        return HOST.matcher(value).matches();
    }

    static Network parse(String cidr) {
        int slash = cidr.indexOf('/');
        if (slash < 0) throw new IllegalArgumentException();
        int address = ip(cidr.substring(0, slash));
        Network network = new Network(address, Integer.parseInt(cidr.substring(slash + 1)));
        if (!network.toString().equals(cidr)) throw new IllegalArgumentException();
        return network;
    }

    boolean assignable(String address) {
        int ip = ip(address);
        return (ip & mask) == base && ip != base && ip != (base | ~mask);
    }

    private static int ip(String address) {
        if (!ADDRESS.matcher(address).matches()) throw new IllegalArgumentException();
        int value = 0;
        for (String part : address.split("\\.")) {
            int octet = Integer.parseInt(part);
            if (octet > 255 || (part.length() > 1 && part.charAt(0) == '0')) {
                throw new IllegalArgumentException();
            }
            value = (value << 8) | octet;
        }
        return value;
    }

    @Override public String toString() {
        return (base >>> 24) + "." + (base >>> 16 & 255) + "." + (base >>> 8 & 255)
                + "." + (base & 255) + "/" + prefix;
    }
}
