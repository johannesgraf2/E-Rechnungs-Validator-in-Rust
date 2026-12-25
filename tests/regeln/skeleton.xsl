<?xml version="1.0" encoding="UTF-8"?>
<!-- Kleine Regeldatei im Aufbau des ISO-Skeletons, so wie Factur-X sie veröffentlicht. -->
<xsl:stylesheet xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:xs="http://www.w3.org/2001/XMLSchema"
                xmlns:svrl="http://purl.oclc.org/dsdl/svrl" xmlns:r="urn:beispiel:rechnung"
                xmlns:k="urn:beispiel:kern" xmlns:u="urn:beispiel:hilfe" version="2.0">
  <xsl:param name="fileNameParameter"/>
  <xsl:output method="xml"/>
  <xsl:function name="u:passt" as="xs:boolean">
    <xsl:param name="soll" as="xs:decimal"/>
    <xsl:param name="ist" as="xs:decimal"/>
    <xsl:value-of select="abs($soll - $ist) &lt;= $spielraum"/>
  </xsl:function>
  <xsl:template match="*" mode="schematron-select-full-path">
    <xsl:apply-templates select="." mode="schematron-get-full-path"/>
  </xsl:template>
  <xsl:template match="*" mode="schematron-get-full-path">
    <xsl:apply-templates select="parent::*" mode="schematron-get-full-path"/>
    <xsl:text>/</xsl:text>
    <xsl:choose>
      <xsl:when test="namespace-uri()=''"><xsl:value-of select="name()"/></xsl:when>
      <xsl:otherwise>
        <xsl:text>*:</xsl:text>
        <xsl:value-of select="local-name()"/>
        <xsl:text>[namespace-uri()='</xsl:text>
        <xsl:value-of select="namespace-uri()"/>
        <xsl:text>']</xsl:text>
      </xsl:otherwise>
    </xsl:choose>
    <xsl:variable name="preceding" select="count(preceding-sibling::*[local-name()=local-name(current())
                                             and namespace-uri() = namespace-uri(current())])"/>
    <xsl:text>[</xsl:text>
    <xsl:value-of select="1+ $preceding"/>
    <xsl:text>]</xsl:text>
  </xsl:template>
  <xsl:template match="node() | @*" mode="schematron-get-full-path-2">
    <xsl:for-each select="ancestor-or-self::*">
      <xsl:text>/</xsl:text>
      <xsl:value-of select="name(.)"/>
      <xsl:if test="preceding-sibling::*[name(.)=name(current())]">
        <xsl:text>[</xsl:text>
        <xsl:value-of select="count(preceding-sibling::*[name(.)=name(current())])+1"/>
        <xsl:text>]</xsl:text>
      </xsl:if>
    </xsl:for-each>
    <xsl:if test="not(self::*)"><xsl:text/>/@<xsl:value-of select="name(.)"/></xsl:if>
  </xsl:template>
  <xsl:template match="node() | @*" mode="schematron-get-full-path-3">
    <xsl:for-each select="ancestor-or-self::*">
      <xsl:text>/</xsl:text>
      <xsl:value-of select="name(.)"/>
      <xsl:if test="parent::*">
        <xsl:text>[</xsl:text>
        <xsl:value-of select="count(preceding-sibling::*[name(.)=name(current())])+1"/>
        <xsl:text>]</xsl:text>
      </xsl:if>
    </xsl:for-each>
    <xsl:if test="not(self::*)"><xsl:text/>/@<xsl:value-of select="name(.)"/></xsl:if>
  </xsl:template>
  <xsl:template match="text()" priority="-1"/>
  <xsl:template match="/">
    <svrl:schematron-output title="Beispiel" schemaVersion="">
      <svrl:active-pattern><xsl:apply-templates/></svrl:active-pattern>
      <xsl:apply-templates select="/" mode="M1"/>
      <svrl:active-pattern><xsl:apply-templates/></svrl:active-pattern>
      <xsl:apply-templates select="/" mode="M2"/>
    </svrl:schematron-output>
  </xsl:template>
  <xsl:param name="spielraum" select="0.01"/>
  <xsl:variable name="laender" select="document('codes.xml')//liste[@name = 'land']/code"/>

  <!-- Muster 1: Der Durchlauf besucht auch Attribute. -->
  <xsl:template match="r:zeile[@art = 'frei']" priority="1003" mode="M1">
    <svrl:fired-rule context="r:zeile[@art = 'frei']"/>
    <xsl:apply-templates select="@*|*" mode="M1"/>
  </xsl:template>
  <xsl:template match="r:zeile" priority="1002" mode="M1">
    <svrl:fired-rule context="r:zeile"/>
    <xsl:variable name="soll" select="xs:decimal(k:menge) * xs:decimal(k:preis)"/>
    <!-- Wird nie gebraucht: Der Fehler darin zählt nicht. -->
    <xsl:variable name="kaputt" select="xs:decimal(../k:nummer)"/>
    <xsl:choose>
      <xsl:when test="u:passt($soll, k:betrag)"/>
      <xsl:otherwise>
        <svrl:failed-assert test="u:passt($soll, k:betrag)">
          <xsl:attribute name="id">Z-1</xsl:attribute>
          <xsl:attribute name="flag">fatal</xsl:attribute>
          <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
          <svrl:text>[Z-1] Zeile <xsl:text/><xsl:value-of select="@nr"/><xsl:text/>: Betrag ist nicht <xsl:text/><xsl:value-of select="$soll"/><xsl:text/>.</svrl:text>
        </svrl:failed-assert>
      </xsl:otherwise>
    </xsl:choose>
    <xsl:if test="k:preis &lt; 5">
      <svrl:successful-report test="k:preis &lt; 5">
        <xsl:attribute name="id">Z-2</xsl:attribute>
        <xsl:attribute name="role">info</xsl:attribute>
        <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
        <svrl:text>[Z-2] kleiner Preis</svrl:text>
      </svrl:successful-report>
    </xsl:if>
    <xsl:apply-templates select="@*|*" mode="M1"/>
  </xsl:template>
  <xsl:template match="k:menge/@einheit" priority="1001" mode="M1">
    <svrl:fired-rule context="k:menge/@einheit"/>
    <xsl:choose>
      <xsl:when test="document('codes.xml')//liste[@name = 'einheit']/code[. = current()]"/>
      <xsl:otherwise>
        <svrl:failed-assert test="document('codes.xml')//liste[@name = 'einheit']/code[. = current()]">
          <xsl:attribute name="id">Z-3</xsl:attribute>
          <xsl:attribute name="flag">warning</xsl:attribute>
          <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
          <svrl:text>[Z-3] unbekannte Einheit</svrl:text>
        </svrl:failed-assert>
      </xsl:otherwise>
    </xsl:choose>
  </xsl:template>
  <xsl:template match="text()" priority="-1" mode="M1"/>
  <xsl:template match="@*|node()" priority="-2" mode="M1">
    <xsl:apply-templates select="@*|*" mode="M1"/>
  </xsl:template>

  <!-- Muster 2: nur Elemente, eine Regel ohne Meldung, dass sie zutraf. -->
  <xsl:template match="/r:rechnung/k:land | //ohne/innen[2]" priority="1001" mode="M2">
    <xsl:choose>
      <xsl:when test=". = $laender"/>
      <xsl:otherwise>
        <svrl:failed-assert test=". = $laender">
          <xsl:attribute name="id">K-1</xsl:attribute>
          <xsl:attribute name="flag">fatal</xsl:attribute>
          <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
          <svrl:text>
            [K-1] unbekanntes Land
          </svrl:text>
        </svrl:failed-assert>
      </xsl:otherwise>
    </xsl:choose>
    <xsl:apply-templates select="*" mode="M2"/>
  </xsl:template>
  <xsl:template match="text()" priority="-1" mode="M2"/>
  <xsl:template match="@*|node()" priority="-2" mode="M2">
    <xsl:apply-templates select="*" mode="M2"/>
  </xsl:template>
</xsl:stylesheet>
