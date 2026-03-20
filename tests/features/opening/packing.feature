Feature: Every packing is read as a stream
  A file is known by its first bytes, never by its name. Up to 4 layers of compressions
  and archives are taken off, one by one, and the data is read as it is unpacked.

  Scenario Outline: A CSV packed as <layers> is read whole
    Given users.csv packed as "<layers>"
    When it is opened
    Then the data is what was packed
    And its first line is "id,name"
    And the compression is "<layers>"
    And the member is "<member>"
    And the chosen file is "<chosen>"
    And all of the file is read

    Examples: Compressions
      | layers              | member | chosen |
      | none                | none   | none   |
      | gzip                | none   | none   |
      | bz2                 | none   | none   |
      | xz                  | none   | none   |
      | lzma                | none   | none   |
      | zstd                | none   | none   |
      | lzip                | none   | none   |
      | compress            | none   | none   |
      | gzip+gzip+gzip+gzip | none   | none   |

    Examples: Archives read by Python
      | layers            | member       | chosen       |
      | zip               | users.csv    | users.csv    |
      | tar               | users.csv    | users.csv    |
      | gzip+tar          | users.csv    | users.csv    |
      | bz2+tar           | users.csv    | users.csv    |
      | xz+tar            | users.csv    | users.csv    |
      | zstd+tar          | users.csv    | users.csv    |
      | zip+gzip          | users.csv.gz | users.csv.gz |
      | gzip+tar+xz       | users.csv.xz | users.csv.xz |
      | zip+gzip+tar+gzip | users.csv.gz | users.tar.gz |

    Examples: Archives read by libarchive
      | layers         | member       | chosen       |
      | 7z             | users.csv    | users.csv    |
      | cpio           | users.csv    | users.csv    |
      | gzip+cpio      | users.csv    | users.csv    |
      | ar             | users.csv    | users.csv    |
      | xar            | users.csv    | users.csv    |
      | 7z+gzip        | users.csv.gz | users.csv.gz |
      | cpio+gzip      | users.csv.gz | users.csv.gz |
      | gzip+cpio+gzip | users.csv.gz | users.csv.gz |
      | zip+cpio       | users.csv    | users.cpio   |

  Scenario Outline: The outer layer is told by the first bytes
    Given users.csv packed as "<layers>"
    Then its outer layer is "<outer>"

    Examples:
      | layers   | outer |
      | none     | none  |
      | gzip+tar | gzip  |
      | zip+gzip | zip   |
      | tar      | tar   |
      | 7z       | 7z    |

  Scenario Outline: Text that only looks like an archive is text
    Given a file "plain.csv" holding <text>
    When it is opened
    Then the data is the file's bytes
    And the compression is "none"

    Examples:
      | text                            |
      | b"070701,Paris\\n070702,Lyon\\n" |
      | b"id-lh5-x\\n1\\n"                |
      | b"7z,yes\\n"                     |
      | b""                             |

  Scenario Outline: Streams of <kind> one after another are read whole
    Given two <kind> streams one after another
    When it is opened
    Then the data is what was packed

    Examples:
      | kind |
      | bz2  |
      | xz   |
      | lzma |

  Scenario Outline: Zeros after a stream of <kind> end it
    Given a <kind> stream and then 1024 zero bytes
    When it is opened
    Then the data is what was packed

    Examples:
      | kind |
      | bz2  |
      | xz   |

  Scenario Outline: zstd is read whole, written <how>
    Given users written by zstd <how>
    When it is opened
    Then the data is what was packed

    Examples:
      | how                                  |
      | with no size in its header           |
      | with a long window                   |
      | as 1 MiB of zeros                    |
      | as a frame, one to skip and a frame  |
      | after a frame to skip                |
      | as nothing                           |
