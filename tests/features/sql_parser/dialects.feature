Feature: Whose dump it is, and what that changes

  Scenario Outline: The first line that tells decides
    Given the dump holding "<first>\n"
    When it is parsed
    Then the dialect is <dialect>
    And a backslash in a string <does> an escape

    Examples:
      | first                                                    | dialect    | does   |
      | -- PostgreSQL database dump                              | "postgres" | is not |
      | --  MySQL dump 10.13                                     | "mysql"    | is     |
      | -- MariaDB dump 10.19                                    | "mysql"    | is     |
      | -- phpMyAdmin SQL Dump                                   | "mysql"    | is     |
      | /*!40101 SET NAMES utf8 */;                              | "mysql"    | is     |
      | SET NAMES utf8;                                          | "mysql"    | is     |
      | CREATE TABLE `t` (a int);                                | "mysql"    | is     |
      | DROP TABLE IF EXISTS `t`;                                | "mysql"    | is     |
      | LOCK TABLES `t` WRITE;                                   | "mysql"    | is     |
      | PRAGMA foreign_keys=OFF;                                 | "sqlite"   | is not |
      | BEGIN TRANSACTION;                                       | "sqlite"   | is not |
      | CREATE TABLE sqlite_sequence(name,seq);                  | "sqlite"   | is not |
      | DELETE FROM sqlite_sequence;                             | "sqlite"   | is not |
      | CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT);   | "sqlite"   | is not |
      | GO                                                       | "mssql"    | is not |
      | USE [shop]                                               | "mssql"    | is not |
      | INSERT INTO [t] VALUES (1)                               | "mssql"    | is not |
      | CREATE TABLE [t] (a int)                                 | "mssql"    | is not |
      | SET QUOTED_IDENTIFIER ON                                 | "mssql"    | is not |
      | SET NOCOUNT ON                                           | "mssql"    | is not |
      | SET ANSI_PADDING ON                                      | "mssql"    | is not |
      | SET client_encoding = 'UTF8';                            | "postgres" | is not |
      | SET standard_conforming_strings = off;                   | "postgres" | is     |
      | SET standard_conforming_strings TO on;                   | "postgres" | is not |
      | COPY t FROM stdin;                                       | "postgres" | is not |
      | CREATE TABLE t (id int AUTO_INCREMENT);                  | null       | is     |
      | INSERT INTO t VALUES ('`');                              | null       | is     |
      | -- a note                                                | null       | is     |

  Scenario: Once decided, a line of another's does not change it
    Given the dump holding "-- MySQL dump\nPRAGMA foreign_keys=OFF;\nUSE [shop]\n"
    When it is parsed
    Then the dialect is "mysql"

  Scenario: A COPY tells it is Postgres's, whatever was told before
    Given the dump holding "-- MySQL dump\nCOPY t (a) FROM stdin;\n1\n\\.\n"
    When it is parsed
    Then the dialect is "postgres"
    And a backslash in a string is not an escape

  Scenario: A GO line after a statement without ";" tells it is SQL Server's
    Given the dump holding "INSERT INTO t VALUES ('C:\\')\nGO\nINSERT INTO t VALUES ('D:\\')\n"
    When it is parsed
    Then the dialect is "mssql"
    And the parsed values of "t" are [["C:\\"], ["D:\\"]]

  Scenario Outline: Backslashes as the dump says
    Given the dump holding "SET standard_conforming_strings = <setting>;\nINSERT INTO t VALUES (<values>);"
    When it is parsed
    Then the parsed values of "t" are [["C:\\", "it's"]]
    And there are no notes

    Examples:
      | setting | values               |
      | on      | 'C:\\\\', E'it\\\\'s'    |
      | off     | 'C:\\\\\\\\', 'it\\\\'s' |

  Scenario Outline: A backslash is an escape in MySQL's dumps only
    Given the dump holding "<first>\nINSERT INTO t VALUES (1,'C:\\new\\');\n"
    When it is parsed
    Then a parsed value is "C:\\new\\"

    Examples:
      | first                                                              |
      | PRAGMA foreign_keys = off;                                         |
      | BEGIN TRANSACTION;                                                 |
      | CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT);  |
      | CREATE TABLE sqlite_sequence(name,seq);                            |
      | USE [shop]\\nGO                                                    |
      | SET IDENTITY_INSERT [dbo].[t] ON                                   |

  Scenario: In MySQL's, or before anything tells, a backslash escapes
    Given the dump holding "INSERT INTO t VALUES (1,'C:\\new\\\\');\n"
    When it is parsed
    Then the parsed values of "t" are [["1", "C:\new\\"]]
