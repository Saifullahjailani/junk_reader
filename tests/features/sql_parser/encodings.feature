Feature: The encoding a dump says it has, and bytes that are no text

  Scenario Outline: What the start of a dump says of its encoding
    Given the dump holding b"<start>"
    Then the dump declares <encoding>

    Examples:
      | start                                                    | encoding      |
      | SET client_encoding = 'UTF8';                            | "utf-8"       |
      | SET client_encoding = 'SQL_ASCII';                       | null          |
      | SET client_encoding = 'LATIN1';                          | "iso8859-1"   |
      | SET client_encoding = 'WIN1251';                         | "cp1251"      |
      | SET client_encoding = 'WIN866';                          | "cp866"       |
      | SET client_encoding = 'LATIN5';                          | "iso8859-9"   |
      | SET client_encoding = 'EUC_CN';                          | "gb2312"      |
      | SET client_encoding = 'WIN1252';                         | null          |
      | SET NAMES utf8;                                          | "utf-8"       |
      | SET NAMES 'utf8mb4';                                     | "utf-8"       |
      | SET NAMES latin1;                                        | null          |
      | SET NAMES binary;                                        | null          |
      | SET NAMES sjis;                                          | "cp932"       |
      | SET NAMES ujis;                                          | "euc_jp"      |
      | /*!40101 SET NAMES utf8mb4 */;                           | "utf-8"       |
      | /*!40101 SET NAMES cp1250 */;                            | "cp1250"      |
      | -- SET NAMES cp1250                                      | null          |
      | SELECT 1; SET NAMES koi8r;                               | "koi8-r"      |
      | CREATE TABLE x (a int) DEFAULT CHARSET=latin2;           | "iso8859-2"   |
      | CREATE TABLE x (a int) DEFAULT CHARSET = greek;          | "iso8859-7"   |
      | SET NAMES utf8; SET client_encoding = 'WIN1250';         | "cp1250"      |
      | INSERT INTO t VALUES (1);                                | null          |

  Scenario Outline: A dump in the encoding it says
    Given the dump "<says>\nINSERT INTO t VALUES (1,'<text>');\n" in "<encoding>"
    Then the dump declares <declared>

    Examples:
      | says                                                 | encoding  | text           | declared    |
      | /*!40101 SET NAMES cp1250 */;                        | cp1250    | Dvořák         | "cp1250"    |
      | SET client_encoding = 'WIN1251';                     | cp1251    | Ёж             | "cp1251"    |
      | SET client_encoding = 'LATIN5';                      | iso8859-9 | Şahin          | "iso8859-9" |
      | CREATE TABLE `x` (`a` int) DEFAULT CHARSET=greek;    | iso8859-7 | Νίκος          | "iso8859-7" |
      | SET NAMES latin1;                                    | utf-8     | Dvořák         | null        |
      | SET NAMES latin1;                                    | cp1251    | Привет, Иванов | null        |
      | SET NAMES latin1;                                    | cp1252    | José           | null        |

  Scenario: Raw bytes beside text, as of a picture, are hex and change nothing else
    Given the dump of a _binary string with the bytes A0 to FF and an escaped NUL
    When it is parsed
    Then the parsed values of "t" are [["Zoë", "0xa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff00"]]
    And there are no notes
    And the dialect is "mysql"

  Scenario Outline: A _binary string is text when its bytes are UTF-8 text, else hex
    Given the INSERT of the row (_binary '<value>')
    When it is parsed as "<encoding>"
    Then the parsed values of "t" are [[<result>]]

    Examples:
      | value | encoding | result   |
      | ab    | utf-8    | "ab"     |
      | Ж     | utf-8    | "Ж"      |
      | Ж     | cp1251   | "0xc6"   |
      | Ж     | ascii    | "Ж"      |
      | \\0   | utf-8    | "0x00"   |
      | a\\tb | utf-8    | "a\tb"   |

  Scenario: Bytes of another encoding stay in a value, for the tables to read
    Given the dump holding b"INSERT INTO t VALUES ('Jos\xe9');\n"
    When it is parsed
    Then the parsed values of "t" are [["Jos\udce9"]]
