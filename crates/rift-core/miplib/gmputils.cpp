/**
 * @file gmputils.cpp
 * @brief Basic classes to for rational arithmetic
 *
 * @author Domenico Salvagnin
 * @author Thorsten Koch
 */

#include "gmputils.h"
#include <string.h>
#include <stdlib.h>
#include <assert.h>
#include <cmath>
#include <cstdint>
#include <limits>
#include <stdexcept>

Rational::Rational(int num, int den)
{
   mpq_init(number);
   mpq_set_si(number, num, den);
   mpq_canonicalize(number);
}

Rational::Rational(double val)
{
   mpq_init(number);
   mpq_set_d(number, val);
   mpq_canonicalize(number);
}

Rational::Rational(const Rational& rhs)
{
   mpq_init(number);
   mpq_set(number, rhs.number);
}

Rational::~Rational()
{
   mpq_clear(number);
}

Rational& Rational::operator=(const Rational& rhs)
{
   if (this != &rhs)
      mpq_set(number, rhs.number);
   return *this;
}

double Rational::toDouble() const
{
   return mpq_get_d(number);
}

double Rational::toNearestDouble() const
{
   double truncated = toDouble();
   if (!std::isfinite(truncated))
      return truncated;
   Rational distance;
   sub(distance, *this, Rational(truncated));
   if (distance.isZero())
      return truncated;
   double neighbor = std::nextafter(truncated, isNegative()
      ? -std::numeric_limits<double>::infinity() : std::numeric_limits<double>::infinity());
   if (!std::isfinite(neighbor))
      return truncated;
   Rational otherDistance;
   sub(otherDistance, Rational(neighbor), *this);
   distance.abs();
   otherDistance.abs();
   // GMP truncates. Resolve ties using the low bit of the IEEE 754 significand.
   std::uint64_t bits;
   static_assert(sizeof(bits) == sizeof(truncated), "expected binary64");
   memcpy(&bits, &truncated, sizeof(bits));
   if (otherDistance < distance || (otherDistance == distance && (bits & 1)))
      return neighbor;
   return truncated;
}

bool Rational::operator==(const Rational& rhs) const
{
   return (mpq_equal(number, rhs.number) != 0);
}

bool Rational::operator!=(const Rational& rhs) const
{
   return (mpq_equal(number, rhs.number) == 0);
}

bool Rational::operator>(const Rational& rhs) const
{
   return (mpq_cmp(number, rhs.number) > 0);
}

bool Rational::operator<(const Rational& rhs) const
{
   return (mpq_cmp(number, rhs.number) < 0);
}

Rational& Rational::operator+=(const Rational& rhs)
{
   mpq_add(number, number, rhs.number);
   mpq_canonicalize(number);
   return *this;
}

Rational& Rational::operator-=(const Rational& rhs)
{
   mpq_sub(number, number, rhs.number);
   mpq_canonicalize(number);
   return *this;
}

Rational& Rational::operator*=(const Rational& rhs)
{
   mpq_mul(number, number, rhs.number);
   mpq_canonicalize(number);
   return *this;
}

void Rational::addProduct(const Rational& op1, const Rational& op2)
{
   mpq_t prod;
   mpq_init(prod);
   mpq_mul(prod, op1.number, op2.number);
   mpq_add(number, number, prod);
   mpq_canonicalize(number);
   mpq_clear(prod);
}

void Rational::abs()
{
   mpq_abs(number, number);
}

void Rational::integralityViolation(Rational& violation) const
{
   // if denominator is 1, then there is no integrality violation for sure
   if( mpz_cmp_ui(mpq_denref(number), 1) == 0 )
   {
      violation.toZero();
      return;
   }
   // otherwise, we must check w.r.t. the given tolerance
   // first calculate the fractional part
   violation = (*this);
   violation.abs();
   mpz_t r;
   mpz_init(r);
   mpz_fdiv_r(r, mpq_numref(violation.number), mpq_denref(violation.number));
   mpq_set_num(violation.number, r);
   mpz_clear(r);
   // then integrality violation
   if( violation > Rational(1, 2) )
      sub(violation, Rational(1,1), violation);
}

void Rational::toZero()
{
   mpq_set_ui(number, 0, 1);
}

bool Rational::isInteger(const Rational& tolerance) const
{
   // if denominator is 1, then it is an integer for sure
   if (mpz_cmp_ui(mpq_denref(number), 1) == 0) return true;
   // otherwise, we must check w.r.t. the given tolerance
   // first calculate the fractional part
   Rational viol(*this);
   viol.abs();
   mpz_t r;
   mpz_init(r);
   mpz_fdiv_r(r, mpq_numref(viol.number), mpq_denref(viol.number));
   mpq_set_num(viol.number, r);
   mpz_clear(r);
   // then integrality violation
   if( viol > Rational(1, 2) )
      sub(viol, Rational(1,1), viol);
   return !(viol > tolerance);
}

bool Rational::isPositive() const
{
   return (mpq_sgn(number) > 0);
}

bool Rational::isNegative() const
{
   return (mpq_sgn(number) < 0);
}

bool Rational::isZero() const
{
   return (mpq_sgn(number) == 0);
}

void Rational::fromString(const char* num)
{
   const char* cursor = num;
   std::string digits;
   if (*cursor == '-')
      digits += '-';
   if (*cursor == '+' || *cursor == '-')
      ++cursor;

   const auto isDigit = [](char ch) { return ch >= '0' && ch <= '9'; };
   size_t sign = digits.size();
   while (isDigit(*cursor))
      digits += *cursor++;
   int exponent = 0;
   if (*cursor == '.')
   {
      ++cursor;
      while (isDigit(*cursor))
      {
         digits += *cursor++;
         --exponent;
      }
   }
   if (digits.size() == sign)
      throw std::invalid_argument(std::string("invalid number: ") + num);
   if (*cursor == 'e' || *cursor == 'E' || *cursor == 'd' || *cursor == 'D')
   {
      char* end;
      long adjustment = strtol(cursor + 1, &end, 10);
      if (end == cursor + 1)
         throw std::invalid_argument(std::string("invalid exponent: ") + num);
      if (adjustment < -4096 || adjustment > 4096)
         throw std::range_error(std::string("unsupported exponent magnitude: ") + num);
      exponent += adjustment;
      cursor = end;
   }
   if (*cursor != '\0')
      throw std::invalid_argument(std::string("invalid number: ") + num);
   if (exponent > 0)
      digits.append(exponent, '0');
   digits += "/1";
   if (exponent < 0)
      digits.append(-exponent, '0');
   if (mpq_set_str(number, digits.c_str(), 10) != 0)
      throw std::invalid_argument(std::string("invalid number: ") + num);
   mpq_canonicalize(number);
}

std::string Rational::toString() const
{
   std::string result(mpz_sizeinbase(mpq_numref(number), 10)
      + mpz_sizeinbase(mpq_denref(number), 10) + 3, '\0');
   mpq_get_str(&result[0], 10, number);
   result.resize(strlen(result.c_str()));
   return result;
}

void add(Rational& res, const Rational& op1, const Rational& op2)
{
   mpq_add(res.number, op1.number, op2.number);
   mpq_canonicalize(res.number);
}

void sub(Rational& res, const Rational& op1, const Rational& op2)
{
   mpq_sub(res.number, op1.number, op2.number);
   mpq_canonicalize(res.number);
}

void mult(Rational& res, const Rational& op1, const Rational& op2)
{
   mpq_mul(res.number, op1.number, op2.number);
   mpq_canonicalize(res.number);
}

void div(Rational& res, const Rational& op1, const Rational& op2)
{
   mpq_div(res.number, op1.number, op2.number);
   mpq_canonicalize(res.number);
}

void min(Rational& res, const Rational& op1, const Rational& op2)
{
   if( mpq_cmp(op1.number, op2.number) < 0 )
      res = op1;
   else
      res = op2;
}

void max(Rational& res, const Rational& op1, const Rational& op2)
{
   if( mpq_cmp(op1.number, op2.number) > 0 )
      res = op1;
   else
      res = op2;
}
